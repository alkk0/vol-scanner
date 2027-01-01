//! Kiwi.com, par son accès public officiel (https://mcp.kiwi.com, sans clé) : presque toutes les compagnies,
//! toutes les dates de la fenêtre en un appel.
//!
//! Un appel ne rend que 15 vols, les moins chers. Depuis Marseille ce sont presque tous des Ryanair, qui cachent les
//! autres. On pose donc plusieurs questions : toutes compagnies, sans Ryanair, puis compagnie par compagnie.

use super::{mcp, RYANAIR};
use crate::lieux::{Filtre, Lieux};
use crate::modele::{Offre, Params};
use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use futures::{stream, StreamExt};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::{sleep_until, Instant};

const ADRESSE: &str = "https://mcp.kiwi.com/";
/// Nombre de vols par réponse : une réponse pleine veut dire qu'il y a une suite.
const PAR_REPONSE: usize = 15;
/// Appels en même temps (service gratuit : on reste discret).
const EN_MEME_TEMPS: usize = 3;

/// Écart entre deux appels : si on va trop vite, Kiwi répond « Something went wrong ».
const ECART: Duration = Duration::from_millis(500);
static PROCHAIN: Mutex<Option<Instant>> = Mutex::const_new(None);

/// Un appel, à son tour ; deux nouveaux essais si Kiwi est débordé (l'erreur arrive avec un statut 200).
async fn appeler(http: &reqwest::Client, d: &Value) -> Result<Value> {
    let mut essai = 0u64;
    loop {
        {
            let mut p = PROCHAIN.lock().await;
            let t = p.unwrap_or_else(Instant::now).max(Instant::now());
            *p = Some(t + ECART);
            drop(p);
            sleep_until(t).await;
        }
        let r = mcp::appeler(http, ADRESSE, "search-flight", d.clone()).await;
        let e = match r {
            Ok(v) => match v["error"].as_str() {
                None => return Ok(v),
                Some(e) => anyhow!("{}", e.chars().take(120).collect::<String>()),
            },
            Err(e) => e,
        };
        if essai == 2 {
            return Err(e);
        }
        essai += 1;
        // Débordé : tout le monde attend un peu.
        *PROCHAIN.lock().await = Some(Instant::now() + Duration::from_secs(2 + essai));
    }
}

/// Groupes de compagnies interrogés à part dans une recherche « partout ».
const COMPAGNIES: &[&str] = &["TO,HV", "U2,EC,DS,W6,W4,W9", "VY,V7,XK", "AT,3O,TU,BJ,AH", "AF,KL", "IB,I2,UX,TP", "LH,LX,OS,SN,PC,TK,BA,AZ"];

/// Ce qu'on cherche : partout, un pays (« MA ») ou une ville ou un aéroport (« RAK »).
fn cibles(filtre: &Filtre) -> Vec<(String, bool)> {
    let precis: Vec<(String, bool)> = filtre
        .pays
        .iter()
        .map(|p| (p.clone(), true))
        .chain(filtre.villes.iter().chain(filtre.aeroports.iter().filter(|a| !filtre.villes.contains(*a))).map(|c| (c.clone(), false)))
        .collect();
    if precis.is_empty() || precis.len() > 14 {
        vec![("anywhere".into(), true)]
    } else {
        precis
    }
}

fn date(d: NaiveDate) -> String {
    d.format("%d/%m/%Y").to_string()
}

fn demande(origine: &str, vers: &str, p: &Params, une_par_ville: bool) -> Value {
    let (rdu, rau) = p.fenetre_retour();
    json!({
        "flyFrom": origine, "flyTo": vers,
        "departureDate": date(p.depart_du), "departureDateTo": date(p.depart_au),
        "returnDate": date(rdu), "returnDateTo": date(rau),
        "nights_in_dst_from": p.nuits_min, "nights_in_dst_to": p.nuits_max,
        "adults": 1, "currency": "EUR", "locale": "fr", "sort": "price",
        "one_for_city": une_par_ville,
        "max_sector_stopovers": p.escales_max,
        // Jamais de correspondance à ses risques (deux billets séparés à enchaîner).
        "allow_self_transfer": false, "allow_diff_airport_connection": false,
    })
}

fn avec(mut d: Value, cle: &str, valeur: impl Into<Value>) -> Value {
    d[cle] = valeur.into();
    d
}

/// `complet` : plusieurs pages et toutes les compagnies ; sinon l'essentiel (veilles, relancées toutes les heures).
pub async fn chercher(http: &reqwest::Client, origine: &str, p: &Params, filtre: &Filtre, lieux: &Lieux, complet: bool) -> Result<Vec<Offre>> {
    let sans = RYANAIR.join(",");
    let mut taches: Vec<(Value, usize)> = Vec::new(); // (demande, nombre de pages)
    let cibles = cibles(filtre);
    for (vers, large) in &cibles {
        let partout = vers == "anywhere";
        let base = demande(origine, vers, p, *large);
        let autres = avec(base.clone(), "exclude_airlines", sans.clone());
        // Une page suffit pour une ville ; un pays ou « partout » en demande plusieurs.
        let pages = match (partout, *large, complet) {
            (true, _, true) => 3,
            (false, true, true) => 2,
            _ => 1,
        };
        taches.push((autres.clone(), pages));
        if !p.sans_ryanair {
            taches.push((base.clone(), if partout { pages } else { 1 }));
        }
        if p.escales_max > 0 && (partout || cibles.len() <= 5) {
            taches.push((avec(autres, "max_sector_stopovers", 0), if partout && complet { 2 } else { 1 }));
        }
        if partout {
            for c in if complet { COMPAGNIES } else { &COMPAGNIES[..4] } {
                taches.push((avec(base.clone(), "select_airlines", *c), 1));
            }
        }
    }
    lancer(http, origine, taches, lieux).await
}

/// Autres dates et autres compagnies vers des villes précises (deuxième passe, sur les plus intéressantes).
pub async fn approfondir(http: &reqwest::Client, origine: &str, p: &Params, villes: &[String], lieux: &Lieux) -> Result<Vec<Offre>> {
    let sans = RYANAIR.join(",");
    let taches = villes.iter().map(|v| (avec(demande(origine, v, p, false), "exclude_airlines", sans.clone()), 1)).collect();
    lancer(http, origine, taches, lieux).await
}

async fn lancer(http: &reqwest::Client, origine: &str, taches: Vec<(Value, usize)>, lieux: &Lieux) -> Result<Vec<Offre>> {
    let total = taches.len();
    let resultats: Vec<Result<Vec<Offre>>> = stream::iter(taches)
        .map(|(d, pages)| async move { suite(http, origine, d, pages, lieux).await })
        .buffer_unordered(EN_MEME_TEMPS)
        .collect()
        .await;
    let mut offres = Vec::new();
    let mut erreurs = Vec::new();
    for r in resultats {
        match r {
            Ok(v) => offres.extend(v),
            Err(e) => erreurs.push(e),
        }
    }
    if !erreurs.is_empty() {
        tracing::warn!("Kiwi : {} demandes sur {total} en erreur ({})", erreurs.len(), erreurs[0]);
        if erreurs.len() == total {
            return Err(anyhow!("{}", erreurs[0]));
        }
    }
    Ok(offres)
}

/// Pages suivantes : la même demande, à partir du dernier prix reçu.
async fn suite(http: &reqwest::Client, origine: &str, mut d: Value, pages: usize, lieux: &Lieux) -> Result<Vec<Offre>> {
    let mut offres = Vec::new();
    for page in 0..pages {
        let v = match appeler(http, &d).await {
            Ok(v) => v,
            Err(e) if page == 0 => return Err(e),
            Err(_) => break,
        };
        let recus = v["itineraries"].as_array().cloned().unwrap_or_default();
        offres.extend(recus.iter().filter_map(|x| offre(x, origine, lieux)));
        let dernier = recus.last().and_then(|x| x["price"].as_f64());
        match dernier {
            Some(prix) if recus.len() >= PAR_REPONSE => d["price_from"] = json!(prix as i64 + 1),
            _ => break,
        }
    }
    Ok(offres)
}

fn offre(x: &Value, origine: &str, lieux: &Lieux) -> Option<Offre> {
    let (a, r) = (&x["outbound"], &x["inbound"]);
    let aeroport = a["to"].as_str()?.to_string();
    let ville_code = lieux.ville_de(&aeroport);
    // Le retour part de la même ville et revient au même endroit.
    if lieux.ville_de(r["from"].as_str()?) != ville_code || lieux.ville_de(r["to"].as_str()?) != lieux.ville_de(origine) {
        return None;
    }
    let depart = a["departureTime"].as_str()?.get(..19)?.to_string();
    let retour = r["departureTime"].as_str()?.get(..19)?.to_string();
    let jour = |s: &str| NaiveDate::parse_from_str(&s[..10], "%Y-%m-%d").ok();
    let segments = || [a, r].into_iter().flat_map(|t| t["segments"].as_array().into_iter().flatten());
    let codes: Vec<&str> = segments().filter_map(|s| s["carrier"].as_str()).collect();
    let (compagnie, compagnie_nom, lowcost) = lieux.compagnies_de(&codes);
    let vols = [a, r].map(|t| {
        let v: Vec<&str> = t["segments"].as_array().into_iter().flatten().filter_map(|s| s["flightNumber"].as_str()).collect();
        v.join(" + ")
    });
    let via = |t: &Value| -> Vec<String> {
        let v = t["route"].as_array().cloned().unwrap_or_default();
        let n = v.len();
        v.iter().skip(1).take(n.saturating_sub(2)).filter_map(|c| c.as_str()).map(|c| lieux.nom_court(c)).collect()
    };
    Some(Offre {
        source: "Kiwi.com".into(),
        origine: a["from"].as_str().unwrap_or(origine).to_string(),
        aeroport_nom: lieux.nom_aeroport(&aeroport),
        ville_code,
        nuits: (jour(&retour)? - jour(&depart)?).num_days(),
        arrivee_aller: a["arrivalTime"].as_str().unwrap_or("").chars().take(19).collect(),
        arrivee_retour: r["arrivalTime"].as_str().unwrap_or("").chars().take(19).collect(),
        aeroport,
        depart,
        retour,
        prix: x["price"].as_f64()?,
        compagnie,
        compagnie_nom,
        lowcost,
        escales_aller: a["stops"].as_i64().unwrap_or(0),
        escales_retour: r["stops"].as_i64().unwrap_or(0),
        via_aller: via(a),
        via_retour: via(r),
        duree_aller: a["durationSeconds"].as_i64().map(|s| s / 60),
        duree_retour: r["durationSeconds"].as_i64().map(|s| s / 60),
        vols: vols.join(" / "),
        photo: x["imageId"].as_str().filter(|i| i.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))).unwrap_or("").to_string(),
        cabine_incluse: x["baggage"]["cabinBag"].as_i64().unwrap_or(0) > 0,
        soute_incluse: x["baggage"]["checkedBag"].as_i64().unwrap_or(0) > 0,
        lien: x["bookingUrl"].as_str().filter(|l| l.starts_with("https://")).unwrap_or("").to_string(),
        ..Default::default()
    })
}
