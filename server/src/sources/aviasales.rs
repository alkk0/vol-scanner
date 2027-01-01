//! Aviasales par l'API de données de Travelpayouts (jeton gratuit : travelpayouts.com, programme Aviasales).
//! Un appel par paire de dates (aller, retour), toutes destinations ou une courte liste de destinations.

use crate::lieux::{Filtre, Lieux};
use crate::modele::{Offre, Params};
use crate::App;
use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use futures::{stream, StreamExt};
use serde_json::Value;

/// Nombre maximum d'appels par aéroport de départ et par recherche.
const MAX_APPELS: usize = 90;

fn entier(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_f64().map(|x| x as i64)).unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
async fn appel(
    http: &reqwest::Client,
    jeton: &str,
    marche: &str,
    origine: &str,
    destination: Option<&str>,
    aller: NaiveDate,
    retour: NaiveDate,
    direct: bool,
) -> Result<Vec<Value>> {
    let mut url = reqwest::Url::parse("https://api.travelpayouts.com/aviasales/v3/prices_for_dates")?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("origin", origine);
        if let Some(d) = destination {
            q.append_pair("destination", d);
        }
        q.append_pair("departure_at", &aller.to_string());
        q.append_pair("return_at", &retour.to_string());
        q.append_pair("one_way", "false");
        q.append_pair("direct", if direct { "true" } else { "false" });
        q.append_pair("sorting", "price");
        q.append_pair("unique", "false");
        q.append_pair("currency", "eur");
        q.append_pair("limit", "1000");
        q.append_pair("page", "1");
        if !marche.is_empty() {
            q.append_pair("market", marche);
        }
    }
    let r = http.get(url).header("X-Access-Token", jeton).send().await?;
    let statut = r.status();
    let v: Value = r.json().await.map_err(|e| anyhow!("réponse {statut} illisible ({e})"))?;
    if !statut.is_success() || v["success"].as_bool() == Some(false) {
        return Err(anyhow!("réponse {statut} : {}", v["error"].as_str().unwrap_or("erreur inconnue")));
    }
    Ok(v["data"].as_array().cloned().unwrap_or_default())
}

fn offre(x: &Value, lieux: &Lieux) -> Option<Offre> {
    let depart = x["departure_at"].as_str()?.chars().take(19).collect::<String>();
    let retour = x["return_at"].as_str()?.chars().take(19).collect::<String>();
    let d = NaiveDate::parse_from_str(depart.get(..10)?, "%Y-%m-%d").ok()?;
    let r = NaiveDate::parse_from_str(retour.get(..10)?, "%Y-%m-%d").ok()?;
    let prix = x["price"].as_f64()?;
    let compagnie = x["airline"].as_str().unwrap_or("").to_string();
    let (compagnie_nom, lowcost) = lieux.compagnie(&compagnie);
    let aeroport = x["destination_airport"].as_str().or(x["destination"].as_str())?.to_string();
    let ville = x["destination"].as_str().map(|s| s.to_string()).unwrap_or_else(|| lieux.ville_de(&aeroport));
    let numero = match &x["flight_number"] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let lien = x["link"].as_str().map(|l| format!("https://www.aviasales.com{l}")).unwrap_or_default();
    Some(Offre {
        source: "Aviasales".into(),
        origine: x["origin_airport"].as_str().or(x["origin"].as_str()).unwrap_or("").to_string(),
        aeroport_nom: lieux.nom_aeroport(&aeroport),
        aeroport,
        ville_code: ville,
        nuits: (r - d).num_days(),
        depart,
        retour,
        prix,
        vols: if numero.is_empty() { compagnie.clone() } else { format!("{compagnie}{numero}") },
        compagnie,
        compagnie_nom,
        lowcost,
        escales_aller: entier(&x["transfers"]),
        escales_retour: entier(&x["return_transfers"]),
        duree_aller: x["duration_to"].as_i64(),
        duree_retour: x["duration_back"].as_i64(),
        lien,
        ..Default::default()
    })
}

pub async fn chercher(app: &App, origine: &str, p: &Params, filtre: &Filtre, jeton: &str) -> Result<Vec<Offre>> {
    let marche = app.reglage("aviasales_marche");
    let destinations: Vec<Option<String>> = match filtre.codes_precis() {
        Some(c) => c.into_iter().map(Some).collect(),
        None => vec![None],
    };
    // Trop de combinaisons : on en garde une sur k, réparties sur toute la fenêtre.
    let mut combos = p.combinaisons();
    let max_combos = (MAX_APPELS / destinations.len()).max(1);
    if combos.len() > max_combos {
        let k = combos.len().div_ceil(max_combos);
        combos = combos.into_iter().step_by(k).collect();
    }
    let direct = p.escales_max == 0;
    let mut taches = Vec::new();
    for dest in &destinations {
        for (a, r) in &combos {
            taches.push((dest.clone(), *a, *r));
        }
    }
    let total = taches.len();
    let resultats: Vec<Result<Vec<Value>>> = stream::iter(taches)
        .map(|(dest, a, r)| {
            let http = &app.http;
            let marche = marche.clone();
            async move { appel(http, jeton, &marche, origine, dest.as_deref(), a, r, direct).await }
        })
        .buffer_unordered(4)
        .collect()
        .await;
    let mut offres = Vec::new();
    let mut erreurs = Vec::new();
    for r in resultats {
        match r {
            Ok(v) => offres.extend(v.iter().filter_map(|x| offre(x, &app.lieux))),
            Err(e) => erreurs.push(e.to_string()),
        }
    }
    if erreurs.len() == total && total > 0 {
        return Err(anyhow!("{}", erreurs[0]));
    }
    if !erreurs.is_empty() {
        tracing::warn!("Aviasales : {} appels sur {total} en erreur ({})", erreurs.len(), erreurs[0]);
    }
    Ok(offres)
}
