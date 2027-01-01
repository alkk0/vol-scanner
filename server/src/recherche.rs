//! Déroulé d'une recherche : vols (toutes les sources en même temps) → tri et doublons → météo → budget sur place →
//! historique des prix → enregistrement → alertes Discord si c'est une veille.

use crate::db::Recherche;
use crate::modele::{climat, passe_filtres, Ailleurs, InfoVille, Offre, Params};
use crate::sources::{self, aviasales, google, kiwi, skiplagged};
use crate::{couts, discord, meteo, App, Etat};
use chrono::Datelike;
use futures::{stream, StreamExt};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Mutex;

/// Offres gardées par ville : la moins chère de chaque compagnie, puis les moins chères.
const PAR_VILLE: usize = 24;
/// Villes pour lesquelles on cherche ensuite d'autres dates et d'autres compagnies.
const A_APPROFONDIR: usize = 10;
/// Prix de Skiplagged sans compagnie ni horaires pour lesquels on demande le détail du vol.
const A_PRECISER: usize = 4;

/// Lance la recherche en arrière-plan.
pub fn lancer(app: Etat, id: i64) {
    let _ = app.db.statut(id, "en_cours", "En file d'attente…");
    tokio::spawn(async move { executer(&app, id, true).await });
}

/// Exécute la recherche (une seule à la fois, pour ménager les sources). `complet` : lancée à la main ;
/// une veille de l'agent pose moins de questions et n'utilise pas le quota de Google.
pub async fn executer(app: &Etat, id: i64, complet: bool) {
    let Ok(_permis) = app.file.acquire().await else { return };
    let r = match app.db.recherche(id) {
        Ok(Some(r)) => r,
        _ => return,
    };
    let mut p: Params = match serde_json::from_value(r.params.clone()) {
        Ok(p) => p,
        Err(e) => {
            let _ = app.db.statut(id, "erreur", &format!("Paramètres illisibles ({e})"));
            return;
        }
    };
    if let Err(e) = p.normaliser() {
        let _ = app.db.statut(id, "erreur", &e);
        return;
    }
    let _ = app.db.statut(id, "en_cours", "Recherche des vols…");
    if let Err(e) = deroule(app, &r, &p, complet).await {
        tracing::warn!("Recherche {id} : {e:#}");
        let _ = app.db.statut(id, "erreur", &format!("{e:#}"));
    }
}

/// Avancement source par source, écrit en base pour que l'interface le montre en direct.
struct Suivi<'a> {
    app: &'a App,
    id: i64,
    lignes: Mutex<Vec<Value>>,
}

impl Suivi<'_> {
    fn noter(&self, source: &str, etat: &str, offres: &[Offre], note: &str) {
        let compagnies: BTreeSet<&str> = offres.iter().map(|o| o.compagnie_nom.as_str()).filter(|c| !c.is_empty() && !c.contains(" + ")).collect();
        let villes: HashSet<&str> = offres.iter().map(|o| o.ville_code.as_str()).collect();
        let ligne = json!({ "source": source, "etat": etat, "offres": offres.len(), "villes": villes.len(), "compagnies": compagnies, "note": note });
        let mut l = self.lignes.lock().unwrap_or_else(|e| e.into_inner());
        match l.iter_mut().find(|x| x["source"] == source) {
            Some(x) => *x = ligne,
            None => l.push(ligne),
        }
        let _ = self.app.db.ecrire_suivi(self.id, &json!(*l));
    }
}

/// Une source, sur tous les aéroports de départ.
async fn interroger(app: &App, source: &str, nom: &str, p: &Params, filtre: &crate::lieux::Filtre, complet: bool, suivi: &Suivi<'_>) -> Vec<Offre> {
    let cle = match source {
        "aviasales" => app.reglage("aviasales_jeton"),
        "google" => app.reglage("serpapi_cle"),
        _ => "-".into(),
    };
    let ignoree = match source {
        "google" if !cle.is_empty() && !complet => "pas dans les veilles, pour garder le quota",
        "aviasales" if cle.is_empty() => "jeton gratuit à ajouter dans Réglages",
        "google" if cle.is_empty() => "clé gratuite à ajouter dans Réglages",
        "skiplagged" if p.escales_max < 2 && filtre.codes_precis().is_none() => "ne dit pas si le vol est direct",
        _ => "",
    };
    if !ignoree.is_empty() {
        suivi.noter(nom, "ignoree", &[], ignoree);
        return vec![];
    }
    suivi.noter(nom, "en_cours", &[], "");
    let mut offres = Vec::new();
    let mut erreur = String::new();
    for o in &p.origines {
        let r = match source {
            "kiwi" => kiwi::chercher(&app.http, o, p, filtre, &app.lieux, complet).await,
            "skiplagged" => skiplagged::chercher(&app.http, o, p, filtre, &app.lieux, complet).await,
            "google" => google::chercher(&app.http, &cle, o, p, filtre, &app.lieux).await,
            "aviasales" => aviasales::chercher(app, o, p, filtre, &cle).await,
            _ => Ok(vec![]),
        };
        match r {
            Ok(v) => offres.extend(v),
            Err(e) => {
                tracing::warn!("{nom} depuis {o} : {e:#}");
                erreur = format!("{e}").chars().take(140).collect();
            }
        }
    }
    suivi.noter(nom, if offres.is_empty() && !erreur.is_empty() { "erreur" } else { "fini" }, &offres, &erreur);
    offres
}

/// Doublons : le même vol vu par plusieurs sources ne fait qu'une offre, au prix le plus bas, et garde les autres prix.
fn regrouper(mut brutes: Vec<Offre>) -> HashMap<String, Vec<Offre>> {
    // À prix égal, l'ordre des sources décide.
    brutes.sort_by(|a, b| a.prix.round().total_cmp(&b.prix.round()).then(sources::rang(&a.source).cmp(&sources::rang(&b.source))));
    let mut par_ville: HashMap<String, Vec<Offre>> = HashMap::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for o in brutes {
        let liste = par_ville.entry(o.ville_code.clone()).or_default();
        if o.compagnie_nom.is_empty() {
            liste.push(o);
            continue;
        }
        match index.get(&o.cle()) {
            Some(&i) => {
                let x = &mut liste[i];
                if x.source != o.source && !x.ailleurs.iter().any(|a| a.source == o.source) {
                    x.ailleurs.push(Ailleurs { source: o.source, prix: o.prix, lien: o.lien });
                }
            }
            None => {
                index.insert(o.cle(), liste.len());
                liste.push(o);
            }
        }
    }
    // Un prix sans compagnie ni horaires ne sert que si on ne connaît aucun vol complet vers la ville.
    for liste in par_ville.values_mut() {
        if liste.iter().any(|o| !o.compagnie_nom.is_empty()) {
            liste.retain(|o| !o.compagnie_nom.is_empty());
        }
    }
    par_ville
}

/// La moins chère de chaque compagnie d'abord (sinon Ryanair prendrait toutes les places), puis les moins chères.
fn garder(liste: Vec<Offre>) -> Vec<Offre> {
    let mut vues: HashSet<String> = HashSet::new();
    let (mut premieres, reste): (Vec<Offre>, Vec<Offre>) = liste.into_iter().partition(|o| vues.insert(o.compagnie_nom.clone()));
    premieres.truncate(PAR_VILLE);
    let place = PAR_VILLE - premieres.len();
    premieres.extend(reste.into_iter().take(place));
    premieres.sort_by(|a, b| a.prix.total_cmp(&b.prix));
    premieres
}

async fn deroule(app: &Etat, r: &Recherche, p: &Params, complet: bool) -> anyhow::Result<()> {
    let id = r.id;
    let filtre = app.lieux.filtre(&p.destinations);
    let mut notes: Vec<String> = Vec::new();
    if !filtre.inconnus.is_empty() {
        notes.push(format!("destinations non reconnues ({})", filtre.inconnus.join(", ")));
    }

    let exclus = app.lieux.filtre(&p.pays_exclus);
    if !exclus.inconnus.is_empty() {
        notes.push(format!("pays à exclure non reconnus ({})", exclus.inconnus.join(", ")));
    }

    // 1. Vols : toutes les sources en même temps
    let suivi = Suivi { app, id, lignes: Mutex::new(Vec::new()) };
    let actives: Vec<&(&str, &str)> = sources::SOURCES.iter().filter(|(s, _)| p.sources.iter().any(|x| x == s)).collect();
    for (_, nom) in &actives {
        suivi.noter(nom, "attente", &[], "");
    }
    let mut brutes: Vec<Offre> =
        futures::future::join_all(actives.iter().map(|(s, nom)| interroger(app, s, nom, p, &filtre, complet, &suivi))).await.into_iter().flatten().collect();
    let pannes: Vec<String> = {
        let l = suivi.lignes.lock().unwrap_or_else(|e| e.into_inner());
        l.iter().filter(|x| x["etat"] == "erreur").map(|x| format!("{} indisponible ({})", x["source"].as_str().unwrap_or(""), x["note"].as_str().unwrap_or(""))).collect()
    };

    // 2. Filtres, doublons, puis deuxième passe : autres dates et compagnies vers les villes les moins chères
    let villes_depart: HashSet<String> = p.origines.iter().map(|o| app.lieux.ville_de(o)).collect();
    let valable = |o: &Offre| {
        let (Some(d), Some(rt)) = (o.date_depart(), o.date_retour()) else { return false };
        let pays = app.lieux.pays_de(&o.ville_code, &o.aeroport);
        let max = p.escales_max as i64;
        o.prix > 0.0
            && p.accepte_dates(d, rt)
            && !villes_depart.contains(&o.ville_code)
            && filtre.accepte(&o.aeroport, &o.ville_code, &pays)
            && !exclus.exclut(&filtre, &o.aeroport, &o.ville_code, &pays)
            && !(p.sans_ryanair && o.compagnie_nom.contains("Ryanair"))
            && (max >= 2 || (o.escales_aller <= max && o.escales_retour <= max))
    };
    brutes.retain(valable);
    let veut = |s: &str| p.sources.iter().any(|x| x == s);
    if complet && !brutes.is_empty() {
        app.db.statut(id, "en_cours", "Autres dates et autres compagnies…")?;
        let ajouts = completer(app, p, &brutes, &filtre, veut("kiwi"), veut("skiplagged")).await;
        brutes.extend(ajouts.into_iter().filter(|o| valable(o)));
    }
    let photos: HashMap<String, String> = brutes.iter_mut().filter(|o| !o.photo.is_empty()).map(|o| (o.ville_code.clone(), std::mem::take(&mut o.photo))).collect();
    let mut offres: Vec<Offre> = regrouper(brutes).into_values().flat_map(garder).collect();
    offres.sort_by(|a, b| a.prix.total_cmp(&b.prix));

    let mut villes: HashMap<String, InfoVille> = HashMap::new();
    for o in &offres {
        villes
            .entry(o.ville_code.clone())
            .or_insert_with(|| {
                let mut v = app.lieux.info_ville(&o.ville_code, &o.aeroport);
                v.photo = photos.get(&o.ville_code).map(|p| format!("https://images.kiwi.com/photos/600x600/{p}.jpg")).unwrap_or_default();
                v
            });
    }

    // 3. Météo pendant le séjour
    if !villes.is_empty() {
        app.db.statut(id, "en_cours", &format!("Météo de {} villes…", villes.len()))?;
    }
    let (debut, fin) = p.periode_sejour();
    let liste: Vec<(String, f64, f64)> = villes.values().map(|v| (v.code.clone(), v.lat, v.lon)).collect();
    let meteos = meteo::pour_villes(app, &liste, debut, fin).await;
    for (c, m) in meteos {
        if let Some(v) = villes.get_mut(&c) {
            v.climat = climat(m.tmax.round()).into(); // classé sur la valeur affichée (arrondie)
            v.meteo = Some(m);
        }
    }

    // 4. Budget sur place
    if !villes.is_empty() {
        app.db.statut(id, "en_cours", "Budget sur place (logement, repas, activités)…")?;
    }
    let liste: Vec<InfoVille> = villes.values().cloned().collect();
    for (c, k) in couts::pour_villes(app, &liste, debut.month(), debut.year()).await {
        if let Some(v) = villes.get_mut(&c) {
            v.couts = Some(k);
        }
    }

    // 5. Historique : meilleur prix par ville parmi les offres qui respectent les filtres
    let (dernier, min_vu) = app.db.historique_precedent(id)?;
    let deja = r.passages > 0;
    let frais = app.frais();
    let mut historique: HashMap<String, f64> = HashMap::new();
    for o in &offres {
        if let Some(v) = villes.get(&o.ville_code) {
            if passe_filtres(o, v, p, &frais) {
                let e = historique.entry(o.ville_code.clone()).or_insert(o.prix);
                if o.prix < *e {
                    *e = o.prix;
                }
            }
        }
    }
    for v in villes.values_mut() {
        v.prix_avant = dernier.get(&v.code).copied();
        v.prix_min_vu = min_vu.get(&v.code).copied();
        v.nouvelle = deja && !min_vu.contains_key(&v.code) && historique.contains_key(&v.code);
    }

    notes.extend(pannes.iter().cloned());
    if offres.is_empty() && !pannes.is_empty() {
        app.db.statut(id, "erreur", &notes.join(" · "))?;
        return Ok(());
    }
    let mut message = format!("{} offres vers {} destinations", offres.len(), villes.len());
    if !notes.is_empty() {
        message.push_str(" · ");
        message.push_str(&notes.join(" · "));
    }
    app.db.enregistrer(id, &offres, &villes, &historique, &message)?;
    tracing::info!("Recherche {id} « {} » : {message}", r.nom);
    if r.veille {
        alerter(app, r, p, &offres, &villes, !deja).await;
    }
    Ok(())
}

/// Deuxième passe d'une recherche lancée à la main.
async fn completer(app: &App, p: &Params, brutes: &[Offre], filtre: &crate::lieux::Filtre, kiwi: bool, skip: bool) -> Vec<Offre> {
    let mut ajouts = Vec::new();
    let groupes = regrouper(brutes.to_vec());
    let mut villes: Vec<(&String, &Vec<Offre>)> = groupes.iter().filter(|(_, v)| !v.is_empty()).collect();
    villes.sort_by(|a, b| a.1[0].prix.total_cmp(&b.1[0].prix));
    // Une ville précise a déjà été cherchée en détail à la première passe.
    if kiwi && filtre.codes_precis().is_none() {
        let codes: Vec<String> = villes.iter().take(A_APPROFONDIR).map(|(c, _)| c.to_string()).collect();
        for o in p.origines.iter().take(2) {
            match kiwi::approfondir(&app.http, o, p, &codes, &app.lieux).await {
                Ok(v) => ajouts.extend(v),
                Err(e) => tracing::warn!("Kiwi, deuxième passe : {e:#}"),
            }
        }
    }
    if skip {
        let mut vagues: Vec<&Offre> = villes.iter().flat_map(|(_, v)| v.iter()).filter(|o| o.compagnie_nom.is_empty()).collect();
        vagues.sort_by(|a, b| a.prix.total_cmp(&b.prix));
        let mut vues = HashSet::new();
        vagues.retain(|o| vues.insert(&o.ville_code));
        let details: Vec<Vec<Offre>> = stream::iter(vagues.into_iter().take(A_PRECISER).cloned().collect::<Vec<Offre>>())
            .map(|o| async move {
                let (Some(a), Some(r)) = (o.date_depart(), o.date_retour()) else { return vec![] };
                skiplagged::route(&app.http, &o.origine, &o.aeroport, a, r, p.escales_max, &app.lieux).await.unwrap_or_default()
            })
            .buffer_unordered(2)
            .collect()
            .await;
        ajouts.extend(details.into_iter().flatten());
    }
    ajouts
}

/// Alertes Discord d'une veille : au premier passage, les 5 meilleures offres ; ensuite, les baisses de prix
/// (au moins « alerte_baisse_pct » % et 5 €) et les nouvelles destinations qui respectent les filtres.
async fn alerter(app: &App, r: &Recherche, p: &Params, offres: &[Offre], villes: &HashMap<String, InfoVille>, premier: bool) {
    if app.reglage("discord_webhook").is_empty() {
        return;
    }
    let frais = app.frais();
    let pct = app.nombre("alerte_baisse_pct", 5.0);
    let mut meilleures: HashMap<&str, &Offre> = HashMap::new();
    for o in offres {
        let Some(v) = villes.get(&o.ville_code) else { continue };
        if !passe_filtres(o, v, p, &frais) {
            continue;
        }
        let e = meilleures.entry(o.ville_code.as_str()).or_insert(o);
        if o.prix < e.prix {
            *e = o;
        }
    }
    let mut choisies: Vec<(&Offre, String)> = Vec::new();
    for (code, o) in &meilleures {
        let Some(v) = villes.get(*code) else { continue };
        if premier {
            choisies.push((o, String::new()));
        } else if v.nouvelle {
            choisies.push((o, "Nouvelle destination".into()));
        } else if let Some(min) = v.prix_min_vu {
            if o.prix <= min - (min * pct / 100.0).max(5.0) {
                choisies.push((o, format!("Baisse, {min:.0} € → {:.0} €", o.prix)));
            }
        }
    }
    choisies.sort_by(|a, b| a.0.prix.total_cmp(&b.0.prix));
    choisies.truncate(if premier { 5 } else { 10 });
    if choisies.is_empty() {
        return;
    }
    let embeds: Vec<Value> = choisies
        .iter()
        .filter_map(|(o, raison)| villes.get(&o.ville_code).map(|v| discord::embed_offre(o, v, p, &frais, raison)))
        .collect();
    let titre = if premier {
        format!("✈️ Veille « {} » lancée : les {} meilleures offres", r.nom, embeds.len())
    } else {
        format!("✈️ {} : {} bonne(s) affaire(s)", r.nom, embeds.len())
    };
    if let Err(e) = discord::envoyer(app, &titre, embeds).await {
        tracing::warn!("Discord : {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(source: &str, compagnie: &str, prix: f64, depart: &str) -> Offre {
        Offre {
            source: source.into(),
            compagnie_nom: compagnie.into(),
            prix,
            origine: "MRS".into(),
            aeroport: "AMS".into(),
            ville_code: "AMS".into(),
            depart: depart.into(),
            retour: "2027-01-22".into(),
            ..Default::default()
        }
    }

    #[test]
    fn doublons_et_prix_sans_compagnie() {
        let g = regrouper(vec![
            o("Kiwi.com", "Ryanair", 50.2, "2027-01-15"),
            o("Google Flights", "Ryanair", 50.4, "2027-01-15T06:00:00"),
            o("Skiplagged", "", 80.0, "2027-01-15"),
            o("Skiplagged", "", 30.0, "2027-01-16"),
            o("Google Flights", "Transavia", 90.0, "2027-01-15"),
            Offre { ville_code: "TYO".into(), ..o("Skiplagged", "", 600.0, "2027-01-15") },
        ]);
        assert_eq!(g["TYO"].len(), 1); // seul prix connu : on le garde
        let v = &g["AMS"];
        assert_eq!(v.len(), 2); // Ryanair (une seule fois) et Transavia
        let fr = v.iter().find(|x| x.compagnie_nom == "Ryanair").unwrap();
        assert_eq!((fr.source.as_str(), fr.ailleurs[0].source.as_str()), ("Google Flights", "Kiwi.com"));
    }

    #[test]
    fn chaque_compagnie_garde_sa_place() {
        let mut v: Vec<Offre> = (0..40).map(|i| o("Kiwi.com", "Ryanair", 20.0 + i as f64, "2027-01-15")).collect();
        v.push(o("Kiwi.com", "Transavia", 200.0, "2027-01-15"));
        let g = garder(v);
        assert_eq!(g.len(), PAR_VILLE);
        assert!(g.iter().any(|x| x.compagnie_nom == "Transavia"));
    }
}
