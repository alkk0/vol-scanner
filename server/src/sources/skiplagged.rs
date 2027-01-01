//! Skiplagged, par son accès public officiel (https://mcp.skiplagged.com/mcp, sans clé). « Partout » rend un prix
//! par destination (une quarantaine), sans compagnie ni horaires ; une route précise rend les vols complets.
//! Les billets « ville cachée » (descendre à l'escale) sont écartés : les compagnies les interdisent.

use super::mcp;
use crate::lieux::{Filtre, Lieux};
use crate::modele::{Offre, Params};
use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

const ADRESSE: &str = "https://mcp.skiplagged.com/mcp";
/// Une demande par couple de dates : on en garde quelques-uns, répartis sur la fenêtre.
/// Le service bloque pendant une minute quand on en demande trop.
const MAX_DATES: usize = 3;
const EN_MEME_TEMPS: usize = 2;

fn dates(p: &Params, max: usize) -> Vec<(NaiveDate, NaiveDate)> {
    let c = p.combinaisons();
    let k = c.len().div_ceil(max).max(1);
    c.into_iter().skip(k / 2).step_by(k).collect()
}

pub async fn chercher(http: &reqwest::Client, origine: &str, p: &Params, filtre: &Filtre, lieux: &Lieux, complet: bool) -> Result<Vec<Offre>> {
    let max = if complet { MAX_DATES } else { 1 };
    let taches: Vec<(Option<String>, NaiveDate, NaiveDate)> = match filtre.codes_precis() {
        Some(codes) => {
            let n = (max / codes.len()).max(1);
            codes.iter().take(max).flat_map(|c| dates(p, n).into_iter().map(move |(a, r)| (Some(c.clone()), a, r))).collect()
        }
        // « Partout » ne dit pas s'il y a des escales : inutile si on veut un vol direct.
        None if p.escales_max < 2 => return Ok(vec![]),
        None => dates(p, max).into_iter().map(|(a, r)| (None, a, r)).collect(),
    };
    let total = taches.len();
    let resultats: Vec<Result<Vec<Offre>>> = stream::iter(taches)
        .map(|(vers, a, r)| async move {
            match vers {
                Some(v) => route(http, origine, &v, a, r, p.escales_max, lieux).await,
                None => partout(http, origine, a, r, lieux).await,
            }
        })
        .buffer_unordered(EN_MEME_TEMPS)
        .collect()
        .await;
    let mut offres = Vec::new();
    let mut erreur = None;
    let mut ratees = 0;
    for r in resultats {
        match r {
            Ok(v) => offres.extend(v),
            Err(e) => {
                ratees += 1;
                erreur = Some(e);
            }
        }
    }
    match erreur {
        Some(e) if ratees == total => Err(anyhow!("{e}")),
        _ => Ok(offres),
    }
}

async fn partout(http: &reqwest::Client, origine: &str, a: NaiveDate, r: NaiveDate, lieux: &Lieux) -> Result<Vec<Offre>> {
    let v = mcp::appeler(http, ADRESSE, "sk_destinations_anywhere", json!({ "from": origine, "depart": a, "return": r, "currency": "EUR" })).await?;
    Ok(v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| x["flightType"].as_str() == Some("Standard"))
        .filter_map(|x| {
            let aeroport = x["destination"]["airport"].as_str()?.to_string();
            Some(Offre {
                source: "Skiplagged".into(),
                origine: origine.to_string(),
                aeroport_nom: lieux.nom_aeroport(&aeroport),
                ville_code: lieux.ville_de(&aeroport),
                aeroport,
                depart: a.to_string(),
                retour: r.to_string(),
                nuits: (r - a).num_days(),
                prix: x["price"]["amount"].as_f64()?,
                escales_aller: -1,
                escales_retour: -1,
                lien: lien(&x["deepLink"]),
                ..Default::default()
            })
        })
        .collect())
}

/// Vols complets sur une route et des dates précises.
pub async fn route(http: &reqwest::Client, origine: &str, vers: &str, a: NaiveDate, r: NaiveDate, escales: u32, lieux: &Lieux) -> Result<Vec<Offre>> {
    let max = ["none", "one", "many"][escales.min(2) as usize];
    let v = mcp::appeler(
        http,
        ADRESSE,
        "sk_flights_search",
        json!({
            "origin": origine, "destination": vers, "departureDate": a, "returnDate": r, "currency": "EUR",
            "sort": "price", "limit": 12, "includeHiddenCity": false, "includeVirtualInterlining": false,
            "maxStops": max,
        }),
    )
    .await?;
    Ok(v["flights"].as_array().into_iter().flatten().filter_map(|x| vol(x, a, r, lieux)).collect())
}

fn lien(v: &Value) -> String {
    v.as_str().filter(|l| l.starts_with("https://skiplagged.com/")).unwrap_or("").to_string()
}

fn vol(x: &Value, a: NaiveDate, r: NaiveDate, lieux: &Lieux) -> Option<Offre> {
    let retour = &x["returnFlight"];
    // Pas de correspondance à ses risques (deux billets séparés à enchaîner).
    let risque = |v: &Value| v["attributes"].as_array().is_some_and(|a| a.iter().any(|t| t == "virtual-interline" || t == "hidden-city"));
    if risque(x) || risque(retour) {
        return None;
    }
    let aeroport = x["arrival"]["airport"].as_str()?.to_string();
    let heure = |v: &Value| v["dateTime"].as_str().unwrap_or("").chars().take(19).collect::<String>();
    // Identifiant « MRS-LIS-…-trip=FR486,FR487 » : les numéros de vol donnent les codes des compagnies.
    let vols = x["id"].as_str()?.split("trip=").nth(1).unwrap_or("").to_string();
    let codes: Vec<&str> = vols.split([',', '-']).filter_map(|n| n.get(..2)).collect();
    let (compagnie, compagnie_nom, lowcost) = lieux.compagnies_de(&codes);
    Some(Offre {
        source: "Skiplagged".into(),
        origine: x["departure"]["airport"].as_str()?.to_string(),
        aeroport_nom: lieux.nom_aeroport(&aeroport),
        ville_code: lieux.ville_de(&aeroport),
        aeroport,
        depart: heure(&x["departure"]),
        retour: heure(&retour["departure"]),
        arrivee_aller: heure(&x["arrival"]),
        arrivee_retour: heure(&retour["arrival"]),
        nuits: (r - a).num_days(),
        prix: x["price"]["amount"].as_f64()?,
        compagnie,
        compagnie_nom,
        lowcost,
        escales_aller: x["layovers"].as_i64().unwrap_or(0),
        escales_retour: retour["layovers"].as_i64().unwrap_or(0),
        duree_aller: minutes(x["duration"].as_str()),
        duree_retour: minutes(retour["duration"].as_str()),
        vols: vols.replace('-', " + ").replace(',', " / "),
        lien: lien(&x["deepLink"]),
        ..Default::default()
    })
}

/// « 1d 2h 25m » en minutes.
fn minutes(s: Option<&str>) -> Option<i64> {
    let mut t = 0;
    for m in s?.split_whitespace() {
        let n: i64 = m.get(..m.len() - 1)?.parse().ok()?;
        t += n * match m.chars().last()? {
            'd' => 1440,
            'h' => 60,
            _ => 1,
        };
    }
    (t > 0).then_some(t)
}

#[cfg(test)]
mod tests {
    #[test]
    fn durees() {
        assert_eq!(super::minutes(Some("2h 25m")), Some(145));
        assert_eq!(super::minutes(Some("1d 1h")), Some(1500));
        assert_eq!(super::minutes(None), None);
    }
}
