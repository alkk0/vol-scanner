//! Les types partagés : paramètres d'une recherche, offres de vol, informations par ville.

use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};

fn def_origines() -> Vec<String> {
    vec!["MRS".into()]
}
fn def_escales() -> u32 {
    2
}
fn def_voyageurs() -> u32 {
    1
}
fn def_sources() -> Vec<String> {
    crate::sources::SOURCES.iter().map(|(id, _)| id.to_string()).collect()
}
fn def_heberg() -> String {
    "hotel".into()
}

/// Ce que l'utilisateur demande. Les dates sont celles du vol aller (départ) et du vol retour.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Params {
    #[serde(default = "def_origines")]
    pub origines: Vec<String>,
    /// Codes IATA (ville ou aéroport), pays (« Maroc », « MA ») ou groupes (« Canaries »). Vide = partout.
    #[serde(default)]
    pub destinations: Vec<String>,
    pub depart_du: NaiveDate,
    pub depart_au: NaiveDate,
    #[serde(default)]
    pub retour_du: Option<NaiveDate>,
    #[serde(default)]
    pub retour_au: Option<NaiveDate>,
    pub nuits_min: i64,
    pub nuits_max: i64,
    /// 0 = direct seulement, 1 = une escale au plus, 2 = peu importe.
    #[serde(default = "def_escales")]
    pub escales_max: u32,
    #[serde(default)]
    pub bagage_soute: bool,
    #[serde(default)]
    pub bagage_cabine: bool,
    /// « chaud », « doux », « frais », « froid ». Vide = tous.
    #[serde(default)]
    pub climats: Vec<String>,
    #[serde(default)]
    pub temp_min: Option<f64>,
    /// Prix maximum du vol aller-retour par personne, bagages compris.
    #[serde(default)]
    pub budget_vol: Option<f64>,
    /// Coût total maximum du voyage (vols, logement, repas, activités), pour tout le groupe.
    #[serde(default)]
    pub budget_total: Option<f64>,
    #[serde(default = "def_voyageurs")]
    pub voyageurs: u32,
    #[serde(default = "def_sources")]
    pub sources: Vec<String>,
    /// Ignorer complètement Ryanair (recherche et alertes).
    #[serde(default)]
    pub sans_ryanair: bool,
    /// Pays (ou villes) à ne jamais proposer : « France », « Algérie »…
    #[serde(default)]
    pub pays_exclus: Vec<String>,
    /// « hotel », « airbnb » ou « auberge ».
    #[serde(default = "def_heberg")]
    pub hebergement: String,
}

impl Params {
    /// Remet les paramètres d'aplomb (majuscules, bornes inversées, limites raisonnables).
    pub fn normaliser(&mut self) -> Result<(), String> {
        let mut o: Vec<String> = Vec::new();
        for x in &self.origines {
            for morceau in x.split([',', ' ', ';']) {
                let c = morceau.trim().to_uppercase();
                if c.len() == 3 && c.chars().all(|ch| ch.is_ascii_alphabetic()) && !o.contains(&c) {
                    o.push(c);
                }
            }
        }
        if o.is_empty() {
            o.push("MRS".into());
        }
        o.truncate(4);
        self.origines = o;
        self.destinations = self
            .destinations
            .iter()
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty())
            .collect();
        if self.depart_au < self.depart_du {
            std::mem::swap(&mut self.depart_au, &mut self.depart_du);
        }
        let aujourdhui = chrono::Local::now().date_naive();
        if self.depart_au < aujourdhui {
            return Err("Les dates de départ sont déjà passées".into());
        }
        if self.depart_du < aujourdhui {
            self.depart_du = aujourdhui;
        }
        if (self.depart_au - self.depart_du).num_days() > 31 {
            return Err("La fenêtre de départ dépasse 31 jours : resserre-la".into());
        }
        if self.nuits_max < self.nuits_min {
            std::mem::swap(&mut self.nuits_max, &mut self.nuits_min);
        }
        self.nuits_min = self.nuits_min.clamp(1, 30);
        self.nuits_max = self.nuits_max.clamp(self.nuits_min, 30);
        if let (Some(a), Some(b)) = (self.retour_du, self.retour_au) {
            if b < a {
                self.retour_du = Some(b);
                self.retour_au = Some(a);
            }
        }
        self.voyageurs = self.voyageurs.clamp(1, 9);
        self.escales_max = self.escales_max.min(2);
        if !["hotel", "airbnb", "auberge"].contains(&self.hebergement.as_str()) {
            self.hebergement = "hotel".into();
        }
        if self.combinaisons().is_empty() {
            return Err("Aucune combinaison de dates possible avec ces dates et cette durée".into());
        }
        Ok(())
    }

    /// Fenêtre des dates de retour possibles.
    pub fn fenetre_retour(&self) -> (NaiveDate, NaiveDate) {
        let du = self.retour_du.unwrap_or(self.depart_du + Duration::days(self.nuits_min));
        let au = self.retour_au.unwrap_or(self.depart_au + Duration::days(self.nuits_max));
        (du, au)
    }

    /// Toutes les paires (aller, retour) compatibles avec les dates et la durée.
    pub fn combinaisons(&self) -> Vec<(NaiveDate, NaiveDate)> {
        let mut v = Vec::new();
        let mut d = self.depart_du;
        while d <= self.depart_au {
            for n in self.nuits_min..=self.nuits_max {
                let r = d + Duration::days(n);
                if self.accepte_dates(d, r) {
                    v.push((d, r));
                }
            }
            d += Duration::days(1);
        }
        v
    }

    pub fn accepte_dates(&self, dep: NaiveDate, ret: NaiveDate) -> bool {
        let (rdu, rau) = self.fenetre_retour();
        let n = (ret - dep).num_days();
        dep >= self.depart_du && dep <= self.depart_au && ret >= rdu && ret <= rau && n >= self.nuits_min && n <= self.nuits_max
    }

    /// Période à couvrir pour la météo : du premier départ au dernier retour.
    pub fn periode_sejour(&self) -> (NaiveDate, NaiveDate) {
        let (_, rau) = self.fenetre_retour();
        (self.depart_du, rau.max(self.depart_du))
    }
}

/// Une offre de vol aller-retour, prix par personne en euros. Escales à -1 : la source ne le dit pas.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Offre {
    pub source: String,
    pub origine: String,
    pub aeroport: String,
    pub aeroport_nom: String,
    pub ville_code: String,
    /// « 2026-12-20T10:15:00 » (heure locale) ou « 2026-12-20 » si l'heure est inconnue.
    pub depart: String,
    pub retour: String,
    pub nuits: i64,
    pub prix: f64,
    pub compagnie: String,
    pub compagnie_nom: String,
    pub lowcost: bool,
    pub escales_aller: i64,
    pub escales_retour: i64,
    pub duree_aller: Option<i64>,
    pub duree_retour: Option<i64>,
    pub vols: String,
    /// Lien de réservation donné par la source (vide si aucun).
    pub lien: String,
    /// Heures d'arrivée, villes d'escale, bagages déjà compris (selon ce que donne la source).
    pub arrivee_aller: String,
    pub arrivee_retour: String,
    pub via_aller: Vec<String>,
    pub via_retour: Vec<String>,
    /// Identifiant de la photo de la ville (images.kiwi.com), si la source en donne un.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub photo: String,
    pub cabine_incluse: bool,
    pub soute_incluse: bool,
    /// Le même vol (dates, compagnie, destination) vu ailleurs, plus cher ou au même prix.
    pub ailleurs: Vec<Ailleurs>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Ailleurs {
    pub source: String,
    pub prix: f64,
    pub lien: String,
}

impl Offre {
    pub fn date_depart(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(self.depart.get(..10)?, "%Y-%m-%d").ok()
    }
    pub fn date_retour(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(self.retour.get(..10)?, "%Y-%m-%d").ok()
    }
    /// Même vol (mêmes dates, même compagnie, même destination) : sert à retirer les doublons entre sources.
    pub fn cle(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.origine,
            self.aeroport,
            self.depart.get(..10).unwrap_or(""),
            self.retour.get(..10).unwrap_or(""),
            self.compagnie_nom
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Meteo {
    /// Moyennes sur la période : maximum et minimum journaliers (°C), pluie (mm par jour).
    pub tmax: f64,
    pub tmin: f64,
    pub pluie: f64,
    /// « prévision » ou « normale » (mêmes dates les deux années précédentes).
    pub source: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Couts {
    pub hotel_nuit: f64,
    pub auberge_nuit: f64,
    pub airbnb_nuit: f64,
    pub repas_jour: f64,
    pub activites_jour: f64,
    pub transport_jour: f64,
    /// Coût de la vie, Marseille = 100.
    pub indice_vie: f64,
    pub a_faire: String,
    pub plats: String,
    pub quartiers: String,
    /// « estimation IA » ou « barème pays ».
    pub source: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct InfoVille {
    pub code: String,
    pub nom: String,
    pub pays: String,
    pub code_pays: String,
    pub lat: f64,
    pub lon: f64,
    pub meteo: Option<Meteo>,
    pub climat: String,
    pub couts: Option<Couts>,
    /// Meilleur prix du vol au passage précédent de la même recherche.
    pub prix_avant: Option<f64>,
    /// Meilleur prix jamais vu pour cette ville dans cette recherche (avant ce passage).
    pub prix_min_vu: Option<f64>,
    /// Photo de la ville (adresse), vide si aucune.
    #[serde(default)]
    pub photo: String,
    /// Ville absente des passages précédents.
    pub nouvelle: bool,
}

pub fn climat(tmax: f64) -> &'static str {
    if tmax >= 22.0 {
        "chaud"
    } else if tmax >= 16.0 {
        "doux"
    } else if tmax >= 8.0 {
        "frais"
    } else {
        "froid"
    }
}

/// Frais de bagages par trajet et par personne (réglables).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Frais {
    pub cabine_lowcost: f64,
    pub soute_lowcost: f64,
    pub cabine_classique: f64,
    pub soute_classique: f64,
}

/// Bagages pour un aller-retour, par personne.
pub fn frais_bagages(o: &Offre, p: &Params, f: &Frais) -> f64 {
    let mut t = 0.0;
    if p.bagage_soute && !o.soute_incluse {
        t += 2.0 * if o.lowcost { f.soute_lowcost } else { f.soute_classique };
    }
    if p.bagage_cabine && !o.cabine_incluse {
        t += 2.0 * if o.lowcost { f.cabine_lowcost } else { f.cabine_classique };
    }
    t
}

/// Coût total estimé du voyage pour tout le groupe. Même calcul que dans l'interface (app.js).
pub fn cout_total(o: &Offre, v: &InfoVille, p: &Params, f: &Frais) -> f64 {
    let n = p.voyageurs as f64;
    let vol = (o.prix + frais_bagages(o, p, f)) * n;
    let Some(c) = &v.couts else { return vol };
    let chambres = ((p.voyageurs + 1) / 2) as f64;
    let nuit = match p.hebergement.as_str() {
        "airbnb" => c.airbnb_nuit * (1.0 + 0.25 * (n - 1.0).max(0.0)),
        "auberge" => c.auberge_nuit * n,
        _ => c.hotel_nuit * chambres,
    };
    let jours = (o.nuits + 1) as f64;
    vol + nuit * o.nuits as f64 + jours * n * (c.repas_jour + c.activites_jour + c.transport_jour)
}

/// L'offre respecte-t-elle les filtres de la recherche (sert aux alertes de l'agent) ?
pub fn passe_filtres(o: &Offre, v: &InfoVille, p: &Params, f: &Frais) -> bool {
    // Prix sans compagnie : pas assez sûr pour l'historique ni pour une alerte.
    if o.compagnie_nom.is_empty() {
        return false;
    }
    if p.sans_ryanair && o.compagnie_nom.contains("Ryanair") {
        return false;
    }
    if p.escales_max < 2 && (o.escales_aller > p.escales_max as i64 || o.escales_retour > p.escales_max as i64) {
        return false;
    }
    if !p.climats.is_empty() && !p.climats.iter().any(|c| c == &v.climat) {
        return false;
    }
    if let (Some(t), Some(m)) = (p.temp_min, &v.meteo) {
        if m.tmax < t {
            return false;
        }
    }
    if let Some(b) = p.budget_vol {
        if o.prix + frais_bagages(o, p, f) > b {
            return false;
        }
    }
    if let Some(b) = p.budget_total {
        if cout_total(o, v, p, f) > b {
            return false;
        }
    }
    true
}
