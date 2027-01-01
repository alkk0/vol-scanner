//! Budget sur place : logement, repas, activités, transport local, coût de la vie, idées.
//! 1. estimation IA par ville (gardée 60 jours en cache) ;
//! 2. sinon barème par pays : un indice approximatif du coût de la vie (Marseille = 100) appliqué à un budget de base.

use crate::db::age_heures;
use crate::ia;
use crate::modele::{Couts, InfoVille};
use crate::App;
use serde_json::Value;
use std::collections::HashMap;

/// Indice approximatif des prix pour un voyageur (logement, restaurants), France = 100.
/// Ordres de grandeur seulement : l'IA les remplace dès qu'elle est configurée.
pub fn indice_pays(code: &str) -> f64 {
    match code {
        "FR" => 100.0, "MC" => 180.0, "ES" => 82.0, "PT" => 78.0, "IT" => 92.0, "GR" => 80.0, "MT" => 85.0,
        "CY" => 85.0, "HR" => 80.0, "SI" => 80.0, "AT" => 105.0, "DE" => 100.0, "CH" => 155.0, "BE" => 100.0,
        "NL" => 110.0, "LU" => 115.0, "GB" => 110.0, "IE" => 115.0, "DK" => 125.0, "SE" => 105.0, "NO" => 130.0,
        "FI" => 105.0, "IS" => 145.0, "EE" => 80.0, "LV" => 70.0, "LT" => 70.0, "PL" => 62.0, "CZ" => 72.0,
        "SK" => 68.0, "HU" => 65.0, "RO" => 58.0, "BG" => 52.0, "RS" => 55.0, "ME" => 62.0, "AL" => 50.0,
        "MK" => 48.0, "BA" => 50.0, "XK" => 45.0, "MD" => 45.0, "UA" => 42.0, "GE" => 48.0, "AM" => 50.0,
        "AZ" => 50.0, "TR" => 55.0, "RU" => 55.0,
        "MA" => 48.0, "TN" => 40.0, "DZ" => 42.0, "EG" => 38.0, "SN" => 60.0, "CV" => 62.0, "CI" => 60.0,
        "GH" => 58.0, "NG" => 55.0, "KE" => 55.0, "TZ" => 55.0, "UG" => 45.0, "RW" => 55.0, "ET" => 45.0,
        "ZA" => 52.0, "NA" => 55.0, "BW" => 60.0, "MU" => 65.0, "MG" => 38.0, "SC" => 120.0, "RE" => 105.0,
        "YT" => 100.0, "MZ" => 50.0, "CM" => 55.0, "GA" => 70.0, "BJ" => 50.0, "TG" => 50.0, "ML" => 50.0,
        "BF" => 45.0, "MR" => 45.0, "GM" => 50.0,
        "AE" => 100.0, "QA" => 100.0, "BH" => 90.0, "KW" => 90.0, "OM" => 75.0, "SA" => 80.0, "JO" => 70.0,
        "IL" => 125.0, "LB" => 65.0,
        "TH" => 50.0, "VN" => 38.0, "KH" => 42.0, "LA" => 38.0, "ID" => 42.0, "MY" => 45.0, "SG" => 120.0,
        "PH" => 45.0, "IN" => 32.0, "LK" => 40.0, "NP" => 32.0, "MV" => 120.0, "CN" => 60.0, "HK" => 110.0,
        "TW" => 70.0, "JP" => 85.0, "KR" => 85.0, "UZ" => 40.0, "KZ" => 45.0,
        "US" => 125.0, "CA" => 105.0, "MX" => 58.0, "CU" => 60.0, "DO" => 60.0, "JM" => 75.0, "PR" => 105.0,
        "CR" => 72.0, "PA" => 70.0, "CO" => 45.0, "PE" => 48.0, "EC" => 52.0, "BO" => 40.0, "CL" => 65.0,
        "AR" => 55.0, "UY" => 75.0, "BR" => 52.0, "BS" => 130.0, "BB" => 110.0, "GP" => 112.0, "MQ" => 112.0,
        "GF" => 110.0, "BL" => 180.0, "MF" => 115.0, "SX" => 115.0,
        "AU" => 110.0, "NZ" => 105.0, "FJ" => 75.0, "PF" => 135.0, "NC" => 130.0,
        _ => 65.0,
    }
}

pub fn bareme(code_pays: &str) -> Couts {
    let i = indice_pays(code_pays);
    let k = i / 100.0;
    let r = |x: f64| (x * k).round();
    Couts {
        hotel_nuit: r(85.0),
        auberge_nuit: r(30.0),
        airbnb_nuit: r(80.0),
        repas_jour: r(35.0),
        activites_jour: r(20.0),
        transport_jour: r(7.0),
        indice_vie: i,
        source: "barème pays".into(),
        ..Default::default()
    }
}

const MOIS: [&str; 12] = [
    "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre",
];

const SYSTEME: &str = "Tu es un spécialiste du voyage à budget raisonnable. Tu donnes des prix réalistes sur place, \
en euros, pour un étudiant français. Tu réponds uniquement avec un objet JSON valide.";

fn nombre(v: &Value, cle: &str, min: f64, max: f64) -> Option<f64> {
    let x = v[cle].as_f64().or_else(|| v[cle].as_str().and_then(|s| s.trim().parse().ok()))?;
    (x >= min && x <= max).then(|| x.round())
}

fn texte(v: &Value, cle: &str) -> String {
    v[cle].as_str().unwrap_or("").chars().take(200).collect::<String>().trim().to_string()
}

fn lire(v: &Value) -> Option<Couts> {
    Some(Couts {
        hotel_nuit: nombre(v, "hotel_nuit", 8.0, 900.0)?,
        auberge_nuit: nombre(v, "auberge_nuit", 3.0, 250.0)?,
        airbnb_nuit: nombre(v, "airbnb_nuit", 8.0, 900.0)?,
        repas_jour: nombre(v, "repas_jour", 3.0, 300.0)?,
        activites_jour: nombre(v, "activites_jour", 0.0, 400.0)?,
        transport_jour: nombre(v, "transport_jour", 0.0, 150.0)?,
        indice_vie: nombre(v, "indice_vie", 10.0, 300.0)?,
        a_faire: texte(v, "a_faire"),
        plats: texte(v, "plats"),
        quartiers: texte(v, "quartiers"),
        source: "estimation IA".into(),
    })
}

/// Coûts pour chaque ville (clé : code de la ville). `mois` de 1 à 12.
pub async fn pour_villes(app: &App, villes: &[InfoVille], mois: u32, annee: i32) -> HashMap<String, Couts> {
    let mut res = HashMap::new();
    let mut a_demander: Vec<&InfoVille> = Vec::new();
    for v in villes {
        let cle = format!("{}-{mois}", v.code);
        match app.db.cache("couts", &cle) {
            Some((d, maj)) if age_heures(&maj) < 24.0 * 60.0 => {
                if let Ok(c) = serde_json::from_str::<Couts>(&d) {
                    res.insert(v.code.clone(), c);
                    continue;
                }
                a_demander.push(v);
            }
            _ => a_demander.push(v),
        }
    }
    if ia::configuree(app) && !a_demander.is_empty() {
        // Au plus 64 nouvelles villes par recherche, pour ménager le quota gratuit : les autres auront le
        // barème cette fois-ci, et l'estimation IA à la recherche suivante.
        for lot in a_demander.chunks(8).take(8) {
            let liste: String = lot
                .iter()
                .map(|v| format!("{} = {}, {}\n", v.code, v.nom, v.pays))
                .collect();
            let demande = format!(
                "Séjour en {} {annee}{}. Pour chaque ville, estime les prix typiques actuels sur place (sans les vols), en euros :\n\
- hotel_nuit : une nuit en chambre double dans un hôtel 2 ou 3 étoiles correct et bien situé\n\
- auberge_nuit : un lit en dortoir dans une auberge de jeunesse bien notée\n\
- airbnb_nuit : une nuit dans un logement entier simple (studio) sur Airbnb, frais compris\n\
- repas_jour : les repas d'une journée pour une personne (petit-déjeuner simple et deux repas dans des restaurants locaux abordables)\n\
- activites_jour : dépense moyenne par jour en visites, entrées et excursions\n\
- transport_jour : transport local moyen par jour\n\
- indice_vie : coût de la vie sur place, Marseille = 100\n\
- a_faire : 3 ou 4 incontournables, en une phrase courte\n\
- plats : 2 ou 3 spécialités à goûter\n\
- quartiers : 1 ou 2 quartiers où loger pour un premier séjour\n\n\
Villes (code = nom, pays) :\n{liste}\n\
Réponds avec {{\"villes\": [{{\"code\": \"...\", \"hotel_nuit\": 0, \"auberge_nuit\": 0, \"airbnb_nuit\": 0, \"repas_jour\": 0, \
\"activites_jour\": 0, \"transport_jour\": 0, \"indice_vie\": 0, \"a_faire\": \"...\", \"plats\": \"...\", \"quartiers\": \"...\"}}]}}",
                MOIS[(mois.clamp(1, 12) - 1) as usize],
                if mois == 12 { " (fêtes de fin d'année)" } else { "" }
            );
            match ia::json(app, SYSTEME, &demande, 3000).await {
                Ok(v) => {
                    for x in v["villes"].as_array().into_iter().flatten() {
                        let code = x["code"].as_str().unwrap_or("").trim().to_uppercase();
                        if !lot.iter().any(|v| v.code == code) {
                            continue;
                        }
                        if let Some(c) = lire(x) {
                            if let Ok(t) = serde_json::to_string(&c) {
                                app.db.ecrire_cache("couts", &format!("{code}-{mois}"), &t);
                            }
                            res.insert(code, c);
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!("Coûts : {e}");
                    break;
                }
            }
        }
    }
    for v in villes {
        res.entry(v.code.clone()).or_insert_with(|| bareme(&v.code_pays));
    }
    res
}
