//! Aéroports, villes, pays et compagnies (fichiers publics de Travelpayouts, en français, sans clé),
//! téléchargés au premier démarrage puis rafraîchis tous les 30 jours.

use crate::modele::InfoVille;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub struct Aeroport {
    pub nom: String,
    pub ville: String,
    pub pays: String,
    pub lat: f64,
    pub lon: f64,
}

pub struct Ville {
    pub nom: String,
    pub pays: String,
    pub lat: f64,
    pub lon: f64,
    pub avec_aeroport: bool,
}

pub struct Compagnie {
    pub nom: String,
    pub lowcost: bool,
}

#[derive(Default)]
pub struct Lieux {
    pub aeroports: HashMap<String, Aeroport>,
    pub villes: HashMap<String, Ville>,
    pub pays: HashMap<String, String>,
    pub compagnies: HashMap<String, Compagnie>,
}

/// Groupes de destinations qu'on peut taper tels quels (codes d'aéroports).
const GROUPES: &[(&str, &[&str])] = &[
    ("canaries", &["TFS", "TFN", "LPA", "ACE", "FUE", "SPC", "VDE", "GMZ"]),
    ("baleares", &["PMI", "IBZ", "MAH"]),
    ("sicile", &["PMO", "CTA", "TPS", "CIY"]),
    ("sardaigne", &["CAG", "OLB", "AHO"]),
    ("corse", &["AJA", "BIA", "CLY", "FSC"]),
    ("crete", &["HER", "CHQ", "JSH"]),
    ("madere", &["FNC"]),
    ("acores", &["PDL", "TER", "HOR"]),
    ("antilles", &["PTP", "FDF", "SXM", "SBH"]),
];

/// Noms français faux ou absents dans les fichiers de Travelpayouts.
const NOMS: &[(&str, &str)] = &[
    ("BUD", "Budapest"), ("TCI", "Tenerife"), ("FEZ", "Fès"), ("LPA", "Las Palmas (Grande Canarie)"),
    ("ACE", "Lanzarote"), ("FUE", "Fuerteventura"), ("PMI", "Palma de Majorque"), ("LCA", "Larnaca"),
    ("MAD", "Madrid"), ("EDI", "Édimbourg"), ("FNC", "Funchal (Madère)"), ("RUN", "Saint-Denis (La Réunion)"),
    ("SID", "Sal (Cap-Vert)"), ("BVC", "Boa Vista (Cap-Vert)"), ("FDF", "Fort-de-France"), ("DPS", "Bali (Denpasar)"),
    ("NBE", "Enfidha"), ("CTA", "Catane"), ("DKR", "Dakar"), ("IZM", "Izmir"), ("BUH", "Bucarest"),
];

/// Compagnies à plusieurs codes, ou au nom peu parlant dans les fichiers de Travelpayouts.
const COMPAGNIES: &[(&[&str], &str)] = &[
    (&["FR", "RK", "RR", "AL"], "Ryanair"), (&["TO", "HV"], "Transavia"), (&["U2", "EC", "DS"], "easyJet"),
    (&["W6", "W4", "W9", "5W"], "Wizz Air"), (&["VY"], "Vueling"), (&["V7"], "Volotea"), (&["PC"], "Pegasus"),
    (&["XK"], "Air Corsica"), (&["AF"], "Air France"), (&["KL"], "KLM"), (&["AT"], "Royal Air Maroc"),
    (&["3O"], "Air Arabia Maroc"), (&["TU"], "Tunisair"), (&["BJ"], "Nouvelair"), (&["AH"], "Air Algérie"),
    (&["TP"], "TAP Portugal"), (&["IB", "I2"], "Iberia"), (&["AZ"], "ITA Airways"), (&["DY", "D8"], "Norwegian"),
];
const LOWCOST: &[&str] = &["FR", "RK", "RR", "AL", "TO", "HV", "U2", "EC", "DS", "W6", "W4", "W9", "5W", "VY", "V7", "PC", "3O", "DY", "D8", "BJ"];

pub fn norm(s: &str) -> String {
    deunicode::deunicode(s)
        .to_lowercase()
        .replace(['-', '\'', '’'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn nom(x: &Value) -> String {
    x["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| x["name_translations"]["en"].as_str())
        .unwrap_or("")
        .to_string()
}

async fn fichier(http: &reqwest::Client, dossier: &Path, f: &str) -> Value {
    let chemin = dossier.join(format!("{f}.json"));
    let vieux = std::fs::metadata(&chemin)
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().map(|d| d.as_secs() > 30 * 86400).unwrap_or(true))
        .unwrap_or(true);
    if vieux {
        let url = format!("https://api.travelpayouts.com/data/fr/{f}.json");
        match http.get(&url).send().await {
            Ok(r) if r.status().is_success() => match r.bytes().await {
                Ok(b) if b.len() > 1000 => {
                    let _ = std::fs::write(&chemin, &b);
                }
                _ => tracing::warn!("{f}.json : téléchargement incomplet"),
            },
            Ok(r) => tracing::warn!("{f}.json : réponse {}", r.status()),
            Err(e) => tracing::warn!("{f}.json : {e}"),
        }
    }
    std::fs::read(&chemin)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

#[derive(Default, Debug)]
pub struct Filtre {
    pub aeroports: HashSet<String>,
    pub villes: HashSet<String>,
    pub pays: HashSet<String>,
    pub inconnus: Vec<String>,
}

impl Filtre {
    pub fn vide(&self) -> bool {
        self.aeroports.is_empty() && self.villes.is_empty() && self.pays.is_empty()
    }
    pub fn accepte(&self, aeroport: &str, ville: &str, pays: &str) -> bool {
        self.vide() || self.aeroports.contains(aeroport) || self.villes.contains(ville) || self.pays.contains(pays)
    }
    /// Lieu écarté par une liste d'exclusion, sauf si la ville ou l'aéroport est demandé précisément.
    pub fn exclut(&self, voulu: &Filtre, aeroport: &str, ville: &str, pays: &str) -> bool {
        !self.vide() && self.accepte(aeroport, ville, pays) && !voulu.aeroports.contains(aeroport) && !voulu.villes.contains(ville)
    }
    /// Destinations à interroger une par une chez Aviasales : seulement une courte liste de villes ou d'aéroports.
    pub fn codes_precis(&self) -> Option<Vec<String>> {
        if self.vide() || !self.pays.is_empty() {
            return None;
        }
        let mut v: Vec<String> = self.villes.iter().chain(self.aeroports.iter()).cloned().collect();
        v.sort();
        v.dedup();
        (v.len() <= 8).then_some(v)
    }
}

#[derive(Serialize)]
pub struct Suggestion {
    pub valeur: String,
    pub libelle: String,
    pub genre: String,
}

impl Lieux {
    pub async fn charger(http: &reqwest::Client, dossier: &Path) -> Lieux {
        let mut l = Lieux::default();
        for x in fichier(http, dossier, "countries").await.as_array().into_iter().flatten() {
            if let Some(c) = x["code"].as_str() {
                l.pays.insert(c.to_string(), nom(x));
            }
        }
        for x in fichier(http, dossier, "cities").await.as_array().into_iter().flatten() {
            let Some(c) = x["code"].as_str() else { continue };
            l.villes.insert(
                c.to_string(),
                Ville {
                    nom: nom(x),
                    pays: x["country_code"].as_str().unwrap_or("").to_string(),
                    lat: x["coordinates"]["lat"].as_f64().unwrap_or(0.0),
                    lon: x["coordinates"]["lon"].as_f64().unwrap_or(0.0),
                    avec_aeroport: x["has_flightable_airport"].as_bool().unwrap_or(false),
                },
            );
        }
        for x in fichier(http, dossier, "airports").await.as_array().into_iter().flatten() {
            let Some(c) = x["code"].as_str() else { continue };
            if x["iata_type"].as_str().unwrap_or("airport") != "airport" {
                continue;
            }
            l.aeroports.insert(
                c.to_string(),
                Aeroport {
                    nom: nom(x),
                    ville: x["city_code"].as_str().unwrap_or("").to_string(),
                    pays: x["country_code"].as_str().unwrap_or("").to_string(),
                    lat: x["coordinates"]["lat"].as_f64().unwrap_or(0.0),
                    lon: x["coordinates"]["lon"].as_f64().unwrap_or(0.0),
                },
            );
        }
        for (code, nom) in NOMS {
            if let Some(v) = l.villes.get_mut(*code) {
                v.nom = nom.to_string();
            }
        }
        for x in fichier(http, dossier, "airlines").await.as_array().into_iter().flatten() {
            let Some(c) = x["code"].as_str() else { continue };
            l.compagnies.insert(
                c.to_string(),
                Compagnie { nom: nom(x), lowcost: x["is_lowcost"].as_bool().unwrap_or(false) },
            );
        }
        tracing::info!(
            "Lieux : {} aéroports, {} villes, {} pays, {} compagnies",
            l.aeroports.len(),
            l.villes.len(),
            l.pays.len(),
            l.compagnies.len()
        );
        l
    }

    pub fn ville_de(&self, aeroport: &str) -> String {
        self.aeroports.get(aeroport).map(|a| a.ville.clone()).filter(|v| !v.is_empty()).unwrap_or_else(|| aeroport.to_string())
    }

    pub fn nom_aeroport(&self, code: &str) -> String {
        self.aeroports.get(code).map(|a| a.nom.clone()).unwrap_or_default()
    }

    pub fn compagnie(&self, code: &str) -> (String, bool) {
        if let Some((_, nom)) = COMPAGNIES.iter().find(|(codes, _)| codes.contains(&code)) {
            return (nom.to_string(), LOWCOST.contains(&code));
        }
        match self.compagnies.get(code) {
            Some(c) => (if c.nom.is_empty() { code.to_string() } else { c.nom.clone() }, c.lowcost),
            None => (code.to_string(), false),
        }
    }

    /// Compagnies d'un aller-retour : code de la première, noms sans répétition, low-cost si l'une l'est.
    pub fn compagnies_de(&self, codes: &[&str]) -> (String, String, bool) {
        let mut noms: Vec<String> = Vec::new();
        let mut lowcost = false;
        for c in codes.iter().filter(|c| !c.is_empty()) {
            let (nom, lc) = self.compagnie(c);
            lowcost |= lc;
            if !noms.contains(&nom) {
                noms.push(nom);
            }
        }
        (codes.first().copied().unwrap_or("").to_string(), noms.join(" + "), lowcost)
    }

    /// Nom de la ville d'un aéroport (pour les escales).
    pub fn nom_court(&self, aeroport: &str) -> String {
        self.villes.get(&self.ville_de(aeroport)).map(|v| v.nom.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| aeroport.to_string())
    }

    /// Aéroports d'une ville (« LON »), ou l'aéroport lui-même.
    pub fn aeroports_de(&self, code: &str) -> Vec<String> {
        if self.aeroports.contains_key(code) {
            return vec![code.to_string()];
        }
        let mut v: Vec<String> = self.aeroports.iter().filter(|(_, a)| a.ville == code).map(|(c, _)| c.clone()).collect();
        v.sort();
        if v.is_empty() { vec![code.to_string()] } else { v }
    }

    pub fn pays_de(&self, ville: &str, aeroport: &str) -> String {
        self.villes
            .get(ville)
            .map(|v| v.pays.clone())
            .or_else(|| self.aeroports.get(aeroport).map(|a| a.pays.clone()))
            .unwrap_or_default()
    }

    /// Informations sur la ville d'arrivée. Les coordonnées sont celles de l'aéroport quand on les a : pour une
    /// île (Tenerife…), le « centre » de la ville tombe parfois en montagne et fausse la météo.
    pub fn info_ville(&self, code: &str, aeroport: &str) -> InfoVille {
        let v = self.villes.get(code);
        let a = self.aeroports.get(aeroport).filter(|a| a.lat != 0.0 || a.lon != 0.0);
        let code_pays = self.pays_de(code, aeroport);
        let nom = v
            .map(|v| v.nom.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| a.map(|a| a.nom.clone()).filter(|n| !n.is_empty()))
            .unwrap_or_else(|| code.to_string());
        InfoVille {
            code: code.to_string(),
            nom,
            pays: self.pays.get(&code_pays).cloned().unwrap_or_default(),
            code_pays,
            lat: a.map(|a| a.lat).or(v.map(|v| v.lat)).unwrap_or(0.0),
            lon: a.map(|a| a.lon).or(v.map(|v| v.lon)).unwrap_or(0.0),
            ..Default::default()
        }
    }

    /// Transforme ce que l'utilisateur a tapé (« Maroc », « RAK », « Canaries », « ES »…) en filtre.
    pub fn filtre(&self, entrees: &[String]) -> Filtre {
        let mut f = Filtre::default();
        for e in entrees {
            let n = norm(e);
            let haut = e.trim().to_uppercase();
            if n.is_empty() {
                continue;
            }
            if let Some((_, codes)) = GROUPES.iter().find(|(g, _)| *g == n) {
                for c in *codes {
                    f.aeroports.insert(c.to_string());
                }
                continue;
            }
            let mut trouve = false;
            if haut.len() == 3 && haut.chars().all(|c| c.is_ascii_alphabetic()) {
                if self.villes.contains_key(&haut) {
                    f.villes.insert(haut.clone());
                    trouve = true;
                }
                if self.aeroports.contains_key(&haut) {
                    f.aeroports.insert(haut.clone());
                    trouve = true;
                }
            }
            if !trouve && haut.len() == 2 && self.pays.contains_key(&haut) {
                f.pays.insert(haut.clone());
                trouve = true;
            }
            if !trouve {
                for (code, nom) in &self.pays {
                    if norm(nom) == n {
                        f.pays.insert(code.clone());
                        trouve = true;
                    }
                }
            }
            if !trouve {
                for (code, v) in &self.villes {
                    if v.avec_aeroport && norm(&v.nom) == n {
                        f.villes.insert(code.clone());
                        trouve = true;
                    }
                }
            }
            if !trouve && n.len() >= 4 {
                for (code, nom) in &self.pays {
                    if norm(nom).starts_with(&n) {
                        f.pays.insert(code.clone());
                        trouve = true;
                    }
                }
            }
            if !trouve {
                f.inconnus.push(e.trim().to_string());
            }
        }
        f
    }

    /// Suggestions pour le champ « Destinations » (groupes, pays, villes avec aéroport).
    pub fn suggerer(&self, q: &str) -> Vec<Suggestion> {
        let n = norm(q);
        let haut = q.trim().to_uppercase();
        let mut v = Vec::new();
        if n.len() < 2 {
            return v;
        }
        if haut.len() == 3 {
            if let Some(ville) = self.villes.get(&haut).filter(|x| x.avec_aeroport) {
                let pays = self.pays.get(&ville.pays).cloned().unwrap_or_default();
                v.push(Suggestion { valeur: haut.clone(), libelle: format!("{}, {} ({})", ville.nom, pays, haut), genre: "ville".into() });
            } else if let Some(a) = self.aeroports.get(&haut) {
                let ville = self.villes.get(&a.ville).map(|x| x.nom.clone()).unwrap_or_default();
                v.push(Suggestion { valeur: haut.clone(), libelle: format!("{} {} ({})", ville, a.nom, haut), genre: "aéroport".into() });
            }
        }
        for (g, _) in GROUPES {
            if g.starts_with(&n) {
                let mut nom = g.to_string();
                nom[..1].make_ascii_uppercase();
                v.push(Suggestion { valeur: nom.clone(), libelle: format!("{nom} (groupe d'îles)"), genre: "groupe".into() });
            }
        }
        let mut pays: Vec<_> = self.pays.iter().filter(|(_, nom)| norm(nom).starts_with(&n)).collect();
        pays.sort_by_key(|(_, nom)| nom.len());
        for (_, nom) in pays.into_iter().take(5) {
            v.push(Suggestion { valeur: nom.clone(), libelle: format!("{nom} (tout le pays)"), genre: "pays".into() });
        }
        let mut villes: Vec<_> = self
            .villes
            .iter()
            .filter(|(_, x)| x.avec_aeroport && norm(&x.nom).starts_with(&n))
            .collect();
        villes.sort_by_key(|(_, x)| (norm(&x.nom) != n, x.nom.len()));
        for (code, x) in villes.into_iter().take(8) {
            let pays = self.pays.get(&x.pays).cloned().unwrap_or_default();
            v.push(Suggestion { valeur: code.clone(), libelle: format!("{}, {} ({})", x.nom, pays, code), genre: "ville".into() });
        }
        v.truncate(12);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pays_exclus() {
        let mut l = Lieux::default();
        l.pays.insert("FR".into(), "France".into());
        l.pays.insert("DZ".into(), "Algérie".into());
        let exclus = l.filtre(&["france".into(), "Algerie".into()]);
        let partout = Filtre::default();
        assert!(exclus.exclut(&partout, "ORY", "PAR", "FR"));
        assert!(exclus.exclut(&partout, "ALG", "ALG", "DZ"));
        assert!(!exclus.exclut(&partout, "SVQ", "SVQ", "ES"));
        assert!(!partout.exclut(&partout, "SVQ", "SVQ", "ES")); // rien d'exclu
        let paris = Filtre { villes: ["PAR".to_string()].into(), ..Default::default() };
        assert!(!exclus.exclut(&paris, "ORY", "PAR", "FR")); // demandé exprès
    }
}
