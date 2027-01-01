//! Base SQLite : réglages, recherches (et veilles), offres du dernier passage, historique des prix, caches.

use crate::modele::{InfoVille, Offre};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

pub struct Db(Mutex<Connection>);

#[derive(Serialize, Clone, Debug)]
pub struct Recherche {
    pub id: i64,
    pub nom: String,
    pub params: Value,
    pub veille: bool,
    pub statut: String,
    pub message: String,
    pub cree_le: String,
    pub lancee_le: Option<String>,
    pub finie_le: Option<String>,
    pub nb_offres: i64,
    pub meilleur_prix: Option<f64>,
    pub meilleure_ville: Option<String>,
    pub passages: i64,
    /// Ce que chaque source a donné au dernier passage, mis à jour pendant la recherche.
    pub suivi: Value,
}

pub fn maintenant() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

const SCHEMA: &str = "
PRAGMA journal_mode=WAL;
CREATE TABLE IF NOT EXISTS reglages (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS recherches (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  nom TEXT NOT NULL,
  params TEXT NOT NULL,
  veille INTEGER NOT NULL DEFAULT 0,
  statut TEXT NOT NULL DEFAULT 'nouvelle',
  message TEXT NOT NULL DEFAULT '',
  cree_le TEXT NOT NULL,
  lancee_le TEXT,
  finie_le TEXT,
  nb_offres INTEGER NOT NULL DEFAULT 0,
  meilleur_prix REAL,
  meilleure_ville TEXT,
  passages INTEGER NOT NULL DEFAULT 0,
  villes TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE IF NOT EXISTS offres (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  recherche_id INTEGER NOT NULL,
  prix REAL NOT NULL,
  donnees TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS offres_recherche ON offres(recherche_id);
CREATE TABLE IF NOT EXISTS historique (
  recherche_id INTEGER NOT NULL,
  ville TEXT NOT NULL,
  prix REAL NOT NULL,
  vu_le TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS historique_recherche ON historique(recherche_id, ville);
CREATE TABLE IF NOT EXISTS cache (
  espace TEXT NOT NULL,
  cle TEXT NOT NULL,
  donnees TEXT NOT NULL,
  maj_le TEXT NOT NULL,
  PRIMARY KEY (espace, cle)
);
";

const COLONNES: &str =
    "id, nom, params, veille, statut, message, cree_le, lancee_le, finie_le, nb_offres, meilleur_prix, meilleure_ville, passages, suivi";

fn ligne_recherche(r: &rusqlite::Row) -> rusqlite::Result<Recherche> {
    let params: String = r.get(2)?;
    Ok(Recherche {
        id: r.get(0)?,
        nom: r.get(1)?,
        params: serde_json::from_str(&params).unwrap_or(Value::Null),
        veille: r.get::<_, i64>(3)? != 0,
        statut: r.get(4)?,
        message: r.get(5)?,
        cree_le: r.get(6)?,
        lancee_le: r.get(7)?,
        finie_le: r.get(8)?,
        nb_offres: r.get(9)?,
        meilleur_prix: r.get(10)?,
        meilleure_ville: r.get(11)?,
        passages: r.get(12)?,
        suivi: r.get::<_, Option<String>>(13)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null),
    })
}

/// Version 0.2 : colonne « suivi », et nouvelles sources ajoutées aux recherches déjà enregistrées.
fn migrer(c: &Connection) -> Result<()> {
    if c.prepare("SELECT suivi FROM recherches LIMIT 1").is_ok() {
        return Ok(());
    }
    c.execute("ALTER TABLE recherches ADD COLUMN suivi TEXT", [])?;
    let anciennes: Vec<(i64, String)> = c
        .prepare("SELECT id, params FROM recherches")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, params) in anciennes {
        let Ok(mut p) = serde_json::from_str::<Value>(&params) else { continue };
        p["sources"] = crate::sources::SOURCES.iter().map(|(s, _)| *s).collect();
        c.execute("UPDATE recherches SET params=?2 WHERE id=?1", params![id, p.to_string()])?;
    }
    Ok(())
}

impl Db {
    pub fn ouvrir(chemin: &Path) -> Result<Db> {
        let c = Connection::open(chemin)?;
        c.execute_batch(SCHEMA)?;
        migrer(&c)?;
        // Une recherche « en cours » au démarrage a été coupée par un arrêt du serveur.
        c.execute(
            "UPDATE recherches SET statut='interrompue', message='Serveur redémarré pendant la recherche' WHERE statut='en_cours'",
            [],
        )?;
        Ok(Db(Mutex::new(c)))
    }

    fn c(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---------- réglages ----------

    pub fn reglage(&self, cle: &str) -> Option<String> {
        self.c()
            .query_row("SELECT valeur FROM reglages WHERE cle=?1", [cle], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn ecrire_reglage(&self, cle: &str, valeur: &str) -> Result<()> {
        self.c().execute(
            "INSERT INTO reglages(cle, valeur) VALUES(?1, ?2) ON CONFLICT(cle) DO UPDATE SET valeur=excluded.valeur",
            params![cle, valeur],
        )?;
        Ok(())
    }

    // ---------- recherches ----------

    pub fn creer_recherche(&self, nom: &str, params: &Value, veille: bool) -> Result<i64> {
        let c = self.c();
        c.execute(
            "INSERT INTO recherches(nom, params, veille, cree_le) VALUES(?1, ?2, ?3, ?4)",
            params![nom, params.to_string(), veille as i64, maintenant()],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn recherche(&self, id: i64) -> Result<Option<Recherche>> {
        Ok(self
            .c()
            .query_row(&format!("SELECT {COLONNES} FROM recherches WHERE id=?1"), [id], ligne_recherche)
            .optional()?)
    }

    pub fn recherches(&self) -> Result<Vec<Recherche>> {
        let c = self.c();
        let mut s = c.prepare(&format!("SELECT {COLONNES} FROM recherches ORDER BY veille DESC, id DESC"))?;
        let v = s.query_map([], ligne_recherche)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    pub fn veilles(&self) -> Result<Vec<Recherche>> {
        Ok(self.recherches()?.into_iter().filter(|r| r.veille).collect())
    }

    pub fn statut(&self, id: i64, statut: &str, message: &str) -> Result<()> {
        let c = self.c();
        if statut == "en_cours" {
            c.execute(
                "UPDATE recherches SET statut=?2, message=?3, lancee_le=COALESCE(CASE WHEN statut='en_cours' THEN lancee_le END, ?4) WHERE id=?1",
                params![id, statut, message, maintenant()],
            )?;
        } else {
            c.execute(
                "UPDATE recherches SET statut=?2, message=?3, finie_le=?4 WHERE id=?1",
                params![id, statut, message, maintenant()],
            )?;
        }
        Ok(())
    }

    pub fn ecrire_suivi(&self, id: i64, suivi: &Value) -> Result<()> {
        self.c().execute("UPDATE recherches SET suivi=?2 WHERE id=?1", params![id, suivi.to_string()])?;
        Ok(())
    }

    pub fn modifier_recherche(&self, id: i64, nom: Option<&str>, veille: Option<bool>, params: Option<&Value>) -> Result<()> {
        let c = self.c();
        if let Some(n) = nom {
            c.execute("UPDATE recherches SET nom=?2 WHERE id=?1", params![id, n])?;
        }
        if let Some(v) = veille {
            c.execute("UPDATE recherches SET veille=?2 WHERE id=?1", params![id, v as i64])?;
        }
        if let Some(p) = params {
            c.execute("UPDATE recherches SET params=?2 WHERE id=?1", params![id, p.to_string()])?;
        }
        Ok(())
    }

    pub fn supprimer_recherche(&self, id: i64) -> Result<()> {
        let c = self.c();
        c.execute("DELETE FROM offres WHERE recherche_id=?1", [id])?;
        c.execute("DELETE FROM historique WHERE recherche_id=?1", [id])?;
        c.execute("DELETE FROM recherches WHERE id=?1", [id])?;
        Ok(())
    }

    /// Remplace les offres de la recherche par celles du passage, et ajoute les meilleurs prix à l'historique.
    pub fn enregistrer(
        &self,
        id: i64,
        offres: &[Offre],
        villes: &HashMap<String, InfoVille>,
        historique: &HashMap<String, f64>,
        message: &str,
    ) -> Result<()> {
        let mut c = self.c();
        let t = c.transaction()?;
        let quand = maintenant();
        t.execute("DELETE FROM offres WHERE recherche_id=?1", [id])?;
        {
            let mut s = t.prepare("INSERT INTO offres(recherche_id, prix, donnees) VALUES(?1, ?2, ?3)")?;
            for o in offres {
                s.execute(params![id, o.prix, serde_json::to_string(o)?])?;
            }
            let mut h = t.prepare("INSERT INTO historique(recherche_id, ville, prix, vu_le) VALUES(?1, ?2, ?3, ?4)")?;
            for (ville, prix) in historique {
                h.execute(params![id, ville, prix, quand])?;
            }
        }
        let meilleure = offres.iter().min_by(|a, b| a.prix.total_cmp(&b.prix));
        let ville = meilleure.and_then(|o| villes.get(&o.ville_code)).map(|v| v.nom.clone());
        t.execute(
            "UPDATE recherches SET statut='fini', message=?2, finie_le=?3, nb_offres=?4, meilleur_prix=?5,
             meilleure_ville=?6, passages=passages+1, villes=?7 WHERE id=?1",
            params![
                id,
                message,
                quand,
                offres.len() as i64,
                meilleure.map(|o| o.prix),
                ville,
                serde_json::to_string(villes)?
            ],
        )?;
        t.commit()?;
        Ok(())
    }

    /// Offres (triées par prix) et informations par ville du dernier passage.
    pub fn resultats(&self, id: i64) -> Result<(Vec<Value>, Value)> {
        let c = self.c();
        let mut s = c.prepare("SELECT donnees FROM offres WHERE recherche_id=?1 ORDER BY prix")?;
        let offres = s
            .query_map([id], |r| r.get::<_, String>(0))?
            .filter_map(|t| t.ok().and_then(|t| serde_json::from_str(&t).ok()))
            .collect();
        let villes: String = c
            .query_row("SELECT villes FROM recherches WHERE id=?1", [id], |r| r.get(0))
            .optional()?
            .unwrap_or_else(|| "{}".into());
        Ok((offres, serde_json::from_str(&villes).unwrap_or(Value::Null)))
    }

    /// Pour chaque ville : meilleur prix au dernier passage, et meilleur prix jamais vu.
    pub fn historique_precedent(&self, id: i64) -> Result<(HashMap<String, f64>, HashMap<String, f64>)> {
        let c = self.c();
        let mut dernier = HashMap::new();
        let mut s = c.prepare(
            "SELECT ville, prix FROM historique WHERE recherche_id=?1
             AND vu_le=(SELECT MAX(vu_le) FROM historique WHERE recherche_id=?1)",
        )?;
        for r in s.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))? {
            let (v, p) = r?;
            dernier.insert(v, p);
        }
        let mut min = HashMap::new();
        let mut s = c.prepare("SELECT ville, MIN(prix) FROM historique WHERE recherche_id=?1 GROUP BY ville")?;
        for r in s.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))? {
            let (v, p) = r?;
            min.insert(v, p);
        }
        Ok((dernier, min))
    }

    pub fn historique_ville(&self, id: i64, ville: &str) -> Result<Vec<(String, f64)>> {
        let c = self.c();
        let mut s = c.prepare("SELECT vu_le, prix FROM historique WHERE recherche_id=?1 AND ville=?2 ORDER BY vu_le")?;
        let v = s
            .query_map(params![id, ville], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    // ---------- caches (météo, coûts) ----------

    pub fn cache(&self, espace: &str, cle: &str) -> Option<(String, String)> {
        self.c()
            .query_row(
                "SELECT donnees, maj_le FROM cache WHERE espace=?1 AND cle=?2",
                params![espace, cle],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn ecrire_cache(&self, espace: &str, cle: &str, donnees: &str) {
        let _ = self.c().execute(
            "INSERT INTO cache(espace, cle, donnees, maj_le) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(espace, cle) DO UPDATE SET donnees=excluded.donnees, maj_le=excluded.maj_le",
            params![espace, cle, donnees, maintenant()],
        );
    }

    pub fn en_cours(&self) -> i64 {
        self.c()
            .query_row("SELECT COUNT(*) FROM recherches WHERE statut='en_cours'", [], |r| r.get(0))
            .unwrap_or(0)
    }
}

/// Âge en heures d'un horodatage « AAAA-MM-JJ HH:MM:SS » (heure locale).
pub fn age_heures(horodatage: &str) -> f64 {
    chrono::NaiveDateTime::parse_from_str(horodatage, "%Y-%m-%d %H:%M:%S")
        .map(|t| (chrono::Local::now().naive_local() - t).num_minutes() as f64 / 60.0)
        .unwrap_or(f64::MAX)
}
