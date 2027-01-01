//! Google Flights, par SerpApi (compte gratuit : 250 recherches réussies par mois).
//! - `chercher` : toutes les destinations d'un coup (Google Travel Explore), deux recherches par départ,
//!   ou les villes demandées. Jamais dans les veilles, qui videraient le quota.
//! - `verifier` : le prix du moment d'un vol précis (bouton « Vérifier le prix »).

use super::RYANAIR;
use crate::lieux::{Filtre, Lieux};
use crate::modele::{Offre, Params};
use chrono::NaiveDate;
use anyhow::{anyhow, Result};
use serde::Deserialize;
use serde_json::{json, Value};

const ADRESSE: &str = "https://serpapi.com/search.json";
/// Nombre de vols renvoyés à l'interface.
const MAX_VOLS: usize = 6;

#[derive(Deserialize)]
pub struct Demande {
    pub origine: String,
    pub destination: String,
    /// « 2026-12-25 »
    pub aller: String,
    pub retour: String,
    /// 0 = direct, 1 = une escale au plus, 2 = peu importe.
    pub escales_max: u32,
}

impl Demande {
    fn valide(&self) -> bool {
        let code = |c: &str| c.len() == 3 && c.chars().all(|x| x.is_ascii_uppercase());
        let date = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok();
        code(&self.origine) && code(&self.destination) && date(&self.aller) && date(&self.retour)
    }
}

pub async fn verifier(http: &reqwest::Client, cle: &str, d: &Demande) -> Result<Value> {
    if cle.is_empty() {
        return Err(anyhow!("Clé SerpApi manquante : à coller dans Réglages"));
    }
    if !d.valide() {
        return Err(anyhow!("Aéroport ou dates invalides"));
    }
    let v = demander(
        http,
        cle,
        &[
            ("engine", "google_flights"),
            ("departure_id", &d.origine),
            ("arrival_id", &d.destination),
            ("outbound_date", &d.aller),
            ("return_date", &d.retour),
            ("type", "1"),
            ("stops", escales(d.escales_max)),
        ],
    )
    .await?;
    lire(&v)
}

fn escales(max: u32) -> &'static str {
    match max {
        0 => "1",
        1 => "2",
        _ => "0",
    }
}

async fn demander(http: &reqwest::Client, cle: &str, params: &[(&str, &str)]) -> Result<Value> {
    // without_url : l'adresse contient la clé, elle ne doit pas finir dans un message d'erreur.
    let r = http
        .get(ADRESSE)
        .query(params)
        .query(&[("adults", "1"), ("currency", "EUR"), ("hl", "fr"), ("gl", "fr"), ("api_key", cle)])
        .send()
        .await
        .map_err(|e| anyhow!("SerpApi injoignable ({})", e.without_url()))?;
    let statut = r.status().as_u16();
    let v: Value = r.json().await.map_err(|e| anyhow!("Réponse {statut} illisible ({})", e.without_url()))?;
    match statut {
        401 | 403 => Err(anyhow!("Clé SerpApi refusée : vérifie-la dans Réglages")),
        429 => Err(anyhow!("Quota SerpApi épuisé (250 recherches gratuites par mois)")),
        _ => Ok(v),
    }
}

/// Recherches SerpApi encore disponibles ce mois-ci (cette demande est gratuite).
pub async fn reste(http: &reqwest::Client, cle: &str) -> Option<i64> {
    let r = http.get("https://serpapi.com/account.json").query(&[("api_key", cle)]).send().await.ok()?;
    let v: Value = r.json().await.ok()?;
    v["total_searches_left"].as_i64()
}

pub async fn chercher(http: &reqwest::Client, cle: &str, origine: &str, p: &Params, filtre: &Filtre, lieux: &Lieux) -> Result<Vec<Offre>> {
    // Google veut des dates exactes : on prend celles du milieu de la fenêtre.
    let combos = p.combinaisons();
    let (a, r) = combos[combos.len() / 2];
    let (aller, retour) = (a.to_string(), r.to_string());
    let commun = [
        ("departure_id", origine),
        ("outbound_date", aller.as_str()),
        ("return_date", retour.as_str()),
        ("type", "1"),
        ("stops", escales(p.escales_max)),
    ];
    let sans = RYANAIR[..2].join(",");
    if let Some(codes) = filtre.codes_precis() {
        let codes: Vec<String> = codes.iter().flat_map(|c| lieux.aeroports_de(c)).take(7).collect();
        let vers = codes.join(",");
        let mut q = commun.to_vec();
        q.extend([("engine", "google_flights"), ("arrival_id", vers.as_str())]);
        if p.sans_ryanair {
            q.push(("exclude_airlines", sans.as_str()));
        }
        let v = demander(http, cle, &q).await?;
        erreur(&v)?;
        return Ok(["best_flights", "other_flights"]
            .iter()
            .flat_map(|k| v[*k].as_array().into_iter().flatten())
            .filter_map(|x| vol(x, &retour, a, r, &v, lieux))
            .collect());
    }
    let mut q = commun.to_vec();
    q.extend([("engine", "google_travel_explore"), ("travel_mode", "1")]);
    let mut q2 = q.clone();
    q2.push(("exclude_airlines", sans.as_str()));
    let mut offres = Vec::new();
    let lots: Vec<&Vec<(&str, &str)>> = if p.sans_ryanair { vec![&q2] } else { vec![&q, &q2] };
    for q in lots {
        let v = demander(http, cle, q).await?;
        erreur(&v)?;
        offres.extend(v["destinations"].as_array().into_iter().flatten().filter_map(|x| destination(x, origine, a, r, p.escales_max, lieux)));
    }
    Ok(offres)
}

/// Une recherche sans résultat est signalée comme une erreur par SerpApi : on la laisse passer.
fn erreur(v: &Value) -> Result<()> {
    match v["error"].as_str() {
        Some(e) if !e.contains("any results") => Err(anyhow!("SerpApi : {e}")),
        _ => Ok(()),
    }
}

/// Une destination de Google Travel Explore : prix, compagnie et escales, sans horaires.
fn destination(x: &Value, origine: &str, a: NaiveDate, r: NaiveDate, escales_max: u32, lieux: &Lieux) -> Option<Offre> {
    let aeroport = x["destination_airport"]["code"].as_str()?.to_string();
    let escales = x["number_of_stops"].as_i64().unwrap_or(0);
    if escales_max < 2 && escales > escales_max as i64 {
        return None;
    }
    let jour = |k: &str, defaut: NaiveDate| x[k].as_str().and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()).unwrap_or(defaut);
    let (a, r) = (jour("start_date", a), jour("end_date", r));
    let code = x["airline_code"].as_str().unwrap_or("");
    let (compagnie, mut nom, lowcost) = lieux.compagnies_de(&[code]);
    if nom.is_empty() {
        nom = x["airline"].as_str().unwrap_or("").to_string();
    }
    Some(Offre {
        source: "Google Flights".into(),
        origine: origine.to_string(),
        aeroport_nom: lieux.nom_aeroport(&aeroport),
        ville_code: lieux.ville_de(&aeroport),
        aeroport,
        depart: a.to_string(),
        retour: r.to_string(),
        nuits: (r - a).num_days(),
        prix: x["flight_price"].as_f64()?,
        compagnie,
        compagnie_nom: nom,
        lowcost,
        escales_aller: escales,
        escales_retour: escales,
        duree_aller: x["flight_duration"].as_i64(),
        ..Default::default()
    })
}

/// Un vol de Google Flights : le prix est celui de l'aller-retour, les horaires ceux de l'aller.
fn vol(x: &Value, retour: &str, a: NaiveDate, r: NaiveDate, v: &Value, lieux: &Lieux) -> Option<Offre> {
    let trajets = x["flights"].as_array()?;
    let (premier, dernier) = (trajets.first()?, trajets.last()?);
    let aeroport = dernier["arrival_airport"]["id"].as_str()?.to_string();
    let numeros: Vec<String> = trajets.iter().filter_map(|t| t["flight_number"].as_str()).map(|n| n.replace(' ', "")).collect();
    let codes: Vec<&str> = numeros.iter().filter_map(|n| n.get(..2)).collect();
    let (compagnie, compagnie_nom, lowcost) = lieux.compagnies_de(&codes);
    let heure = |t: &Value| t["time"].as_str().map(|s| format!("{}:00", s.replace(' ', "T"))).unwrap_or_default();
    let escales = trajets.len() as i64 - 1;
    Some(Offre {
        source: "Google Flights".into(),
        origine: premier["departure_airport"]["id"].as_str()?.to_string(),
        aeroport_nom: lieux.nom_aeroport(&aeroport),
        ville_code: lieux.ville_de(&aeroport),
        aeroport,
        depart: heure(&premier["departure_airport"]),
        arrivee_aller: heure(&dernier["arrival_airport"]),
        retour: retour.to_string(),
        nuits: (r - a).num_days(),
        prix: x["price"].as_f64()?,
        compagnie,
        compagnie_nom,
        lowcost,
        escales_aller: escales,
        escales_retour: escales,
        duree_aller: x["total_duration"].as_i64(),
        vols: numeros.join(" + "),
        lien: v["search_metadata"]["google_flights_url"].as_str().filter(|l| l.starts_with("https://www.google.")).unwrap_or("").to_string(),
        ..Default::default()
    })
}

/// Résume la réponse : les vols les moins chers, et si le prix est bas ou élevé pour ce trajet.
fn lire(v: &Value) -> Result<Value> {
    erreur(v)?;
    let mut vols: Vec<Value> = ["best_flights", "other_flights"]
        .iter()
        .flat_map(|k| v[*k].as_array().cloned().unwrap_or_default())
        .filter_map(|o| resumer(&o))
        .collect();
    vols.sort_by(|a, b| a["prix"].as_f64().unwrap_or(f64::MAX).total_cmp(&b["prix"].as_f64().unwrap_or(f64::MAX)));
    vols.truncate(MAX_VOLS);
    let p = &v["price_insights"];
    Ok(json!({
        "vols": vols,
        "niveau": p["price_level"].as_str().unwrap_or(""),
        "habituel": p["typical_price_range"],
        "lien": v["search_metadata"]["google_flights_url"].as_str().unwrap_or(""),
    }))
}

fn resumer(o: &Value) -> Option<Value> {
    let prix = o["price"].as_f64()?;
    let trajets = o["flights"].as_array()?;
    let heure = |t: &Value, bout: &str| -> String {
        t[bout]["time"].as_str().and_then(|s| s.split_whitespace().nth(1)).unwrap_or("").to_string()
    };
    let mut compagnies: Vec<String> = Vec::new();
    for t in trajets {
        let c = t["airline"].as_str().unwrap_or("").to_string();
        if !c.is_empty() && !compagnies.contains(&c) {
            compagnies.push(c);
        }
    }
    Some(json!({
        "prix": prix,
        "compagnies": compagnies.join(" + "),
        "depart": heure(trajets.first()?, "departure_airport"),
        "arrivee": heure(trajets.last()?, "arrival_airport"),
        "escales": trajets.len() - 1,
        "duree": o["total_duration"].as_i64(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_la_reponse() {
        let v = json!({
            "search_metadata": { "google_flights_url": "https://www.google.com/travel/flights?tfs=x" },
            "best_flights": [{ "price": 180, "total_duration": 300, "flights": [
                { "airline": "Iberia", "departure_airport": { "time": "2026-12-25 07:10" }, "arrival_airport": { "time": "2026-12-25 08:30" } },
                { "airline": "Iberia", "departure_airport": { "time": "2026-12-25 10:00" }, "arrival_airport": { "time": "2026-12-25 12:10" } } ] }],
            "other_flights": [
                { "price": 95, "total_duration": 120, "flights": [
                    { "airline": "Transavia", "departure_airport": { "time": "2026-12-25 14:05" }, "arrival_airport": { "time": "2026-12-25 16:05" } }] },
                { "total_duration": 90, "flights": [{ "airline": "Sans prix" }] }],
            "price_insights": { "lowest_price": 95, "price_level": "low", "typical_price_range": [110, 220] }
        });
        let r = lire(&v).unwrap();
        assert_eq!(r["vols"].as_array().unwrap().len(), 2);
        assert_eq!(r["vols"][0]["compagnies"], "Transavia");
        assert_eq!(r["vols"][0]["escales"], 0);
        assert_eq!(r["vols"][1]["depart"], "07:10");
        assert_eq!(r["vols"][1]["arrivee"], "12:10");
        assert_eq!(r["vols"][1]["escales"], 1);
        assert_eq!(r["niveau"], "low");
    }

    #[test]
    fn destination_de_google_explore() {
        let x = json!({ "destination_airport": { "code": "LGW" }, "flight_price": 36, "number_of_stops": 1, "airline": "easyJet", "airline_code": "U2" });
        let d = |j| NaiveDate::from_ymd_opt(2027, 1, j).unwrap();
        let o = destination(&x, "MRS", d(15), d(22), 2, &Lieux::default()).unwrap();
        assert_eq!((o.prix, o.nuits, o.compagnie_nom.as_str(), o.escales_aller), (36.0, 7, "easyJet", 1));
        assert!(destination(&x, "MRS", d(15), d(22), 0, &Lieux::default()).is_none());
    }

    #[test]
    fn aucun_vol_et_erreur() {
        let vide = json!({ "error": "Google Flights hasn't returned any results for this query." });
        assert!(lire(&vide).unwrap()["vols"].as_array().unwrap().is_empty());
        assert!(lire(&json!({ "error": "Invalid parameter" })).is_err());
    }
}
