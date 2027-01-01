//! Météo de la destination pendant le séjour, par Open-Meteo (gratuit, sans clé).
//! Séjour dans les 15 prochains jours : vraie prévision. Plus loin : « normale », c'est-à-dire la météo
//! observée aux mêmes dates les deux années précédentes.

use crate::db::age_heures;
use crate::modele::Meteo;
use crate::App;
use chrono::{Datelike, Duration, NaiveDate};
use serde_json::Value;

fn decaler(d: NaiveDate, ans: i32) -> NaiveDate {
    NaiveDate::from_ymd_opt(d.year() + ans, d.month(), d.day())
        .or_else(|| NaiveDate::from_ymd_opt(d.year() + ans, d.month(), 28))
        .unwrap_or(d)
}

fn nombres(v: &Value) -> Vec<f64> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default()
}

fn moyenne(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

/// Villes par demande : Open-Meteo accepte des listes de coordonnées, et refuse trop de demandes à la fois.
const PAR_LOT: usize = 40;

type Mesures = (Vec<f64>, Vec<f64>, Vec<f64>);

/// Mesures journalières d'un lot de lieux, dans l'ordre. Un seul nouvel essai si le service est saturé.
async fn journalier(app: &App, base: &str, lieux: &[&(String, f64, f64)], du: NaiveDate, au: NaiveDate) -> Option<Vec<Mesures>> {
    let liste = |f: fn(&(String, f64, f64)) -> f64| lieux.iter().map(|l| format!("{:.3}", f(l))).collect::<Vec<_>>().join(",");
    let url = format!(
        "{base}?latitude={}&longitude={}&daily=temperature_2m_max,temperature_2m_min,precipitation_sum&timezone=auto&start_date={du}&end_date={au}",
        liste(|l| l.1),
        liste(|l| l.2)
    );
    let mut r = app.http.get(&url).send().await.ok()?;
    if r.status().as_u16() == 429 {
        tokio::time::sleep(std::time::Duration::from_secs(8)).await;
        r = app.http.get(&url).send().await.ok()?;
    }
    if !r.status().is_success() {
        tracing::warn!("Open-Meteo : {}", r.status());
        return None;
    }
    let v: Value = r.json().await.ok()?;
    let un = [v.clone()];
    let tous = v.as_array().map(|a| a.as_slice()).unwrap_or(&un);
    (tous.len() == lieux.len()).then(|| {
        tous.iter()
            .map(|x| {
                let d = &x["daily"];
                (nombres(&d["temperature_2m_max"]), nombres(&d["temperature_2m_min"]), nombres(&d["precipitation_sum"]))
            })
            .collect()
    })
}

pub async fn pour_villes(app: &App, villes: &[(String, f64, f64)], debut: NaiveDate, fin: NaiveDate) -> Vec<(String, Meteo)> {
    let aujourdhui = chrono::Local::now().date_naive();
    let horizon = aujourdhui + Duration::days(15);
    let prevision = debut <= horizon && fin >= aujourdhui;
    let cle = |lat: f64, lon: f64| format!("{lat:.2},{lon:.2},{debut},{fin},{}", if prevision { "p" } else { "n" });
    let duree = if prevision { 6.0 } else { 24.0 * 60.0 };
    let mut trouvees = Vec::new();
    let mut manquantes = Vec::new();
    for v in villes.iter().filter(|v| v.1 != 0.0 || v.2 != 0.0) {
        let en_cache = app.db.cache("meteo", &cle(v.1, v.2)).filter(|(_, maj)| age_heures(maj) < duree);
        match en_cache.and_then(|(d, _)| serde_json::from_str::<Meteo>(&d).ok()) {
            Some(m) => trouvees.push((v.0.clone(), m)),
            None => manquantes.push(v),
        }
    }
    let periodes: Vec<(&str, NaiveDate, NaiveDate)> = if prevision {
        vec![("https://api.open-meteo.com/v1/forecast", debut.max(aujourdhui), fin.min(horizon))]
    } else {
        (1..=2).map(|a| ("https://archive-api.open-meteo.com/v1/archive", decaler(debut, -a), decaler(fin, -a))).collect()
    };
    for lot in manquantes.chunks(PAR_LOT) {
        let mut mesures: Vec<Mesures> = vec![Default::default(); lot.len()];
        for (base, du, au) in &periodes {
            for (i, (x, n, p)) in journalier(app, base, lot, *du, *au).await.unwrap_or_default().into_iter().enumerate() {
                mesures[i].0.extend(x);
                mesures[i].1.extend(n);
                mesures[i].2.extend(p);
            }
        }
        for (v, (tx, tn, pl)) in lot.iter().zip(mesures) {
            let Some(tmax) = moyenne(&tx) else { continue };
            let arrondi = |x: f64| (x * 10.0).round() / 10.0;
            let m = Meteo {
                tmax: arrondi(tmax),
                tmin: arrondi(moyenne(&tn).unwrap_or(tmax - 8.0)),
                pluie: arrondi(moyenne(&pl).unwrap_or(0.0)),
                source: if prevision { "prévision" } else { "normale" }.into(),
            };
            if let Ok(t) = serde_json::to_string(&m) {
                app.db.ecrire_cache("meteo", &cle(v.1, v.2), &t);
            }
            trouvees.push((v.0.clone(), m));
        }
    }
    trouvees
}
