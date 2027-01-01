//! Alertes Discord par webhook (Paramètres du salon › Intégrations › Webhooks).

use crate::modele::{cout_total, frais_bagages, Frais, InfoVille, Offre, Params};
use crate::App;
use anyhow::{bail, Result};
use chrono::{Datelike, NaiveDateTime, Timelike};
use serde_json::{json, Value};

const JOURS: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];
const MOIS: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

pub fn date_fr(s: &str) -> String {
    let t = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .or_else(|| chrono::NaiveDate::parse_from_str(s.get(..10).unwrap_or(""), "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0)));
    let Some(t) = t else { return s.to_string() };
    let base = format!("{} {} {}", JOURS[t.weekday().num_days_from_monday() as usize], t.day(), MOIS[t.month0() as usize]);
    if t.hour() == 0 && t.minute() == 0 {
        base
    } else {
        format!("{base} {}h{:02}", t.hour(), t.minute())
    }
}

pub fn skyscanner(o: &Offre, adultes: u32) -> String {
    let court = |s: &str| s.get(2..10).unwrap_or("").replace('-', "");
    format!(
        "https://www.skyscanner.fr/transport/vols/{}/{}/{}/{}/?adultsv2={adultes}&rtn=1",
        o.origine.to_lowercase(),
        o.aeroport.to_lowercase(),
        court(&o.depart),
        court(&o.retour)
    )
}

pub fn embed_offre(o: &Offre, v: &InfoVille, p: &Params, f: &Frais, raison: &str) -> Value {
    let bagages = frais_bagages(o, p, f);
    let escales = if o.escales_aller < 0 {
        "escales à vérifier".to_string()
    } else if o.escales_aller + o.escales_retour == 0 {
        "vol direct".to_string()
    } else {
        format!("{} escale(s) à l'aller, {} au retour", o.escales_aller, o.escales_retour)
    };
    let mut lignes = vec![
        format!("**{}** → **{}** · {} nuits", date_fr(&o.depart), date_fr(&o.retour), o.nuits),
        format!("{} · {escales} · depuis {}", if o.compagnie_nom.is_empty() { "Compagnie à vérifier" } else { &o.compagnie_nom }, o.origine),
    ];
    if bagages > 0.0 {
        lignes.push(format!("Vol {:.0} € + bagages environ {:.0} €", o.prix, bagages));
    }
    if let Some(m) = &v.meteo {
        lignes.push(format!("Météo {:.0}° le jour, {:.0}° la nuit ({})", m.tmax, m.tmin, m.source));
    }
    if v.couts.is_some() {
        lignes.push(format!("Voyage complet estimé à {:.0} € pour {} pers.", cout_total(o, v, p, f), p.voyageurs));
    }
    if !raison.is_empty() {
        lignes.push(format!("**{raison}**"));
    }
    let couleur = match v.climat.as_str() {
        "chaud" => 0xE8590C,
        "doux" => 0xF2B705,
        "frais" => 0x4C9BE8,
        "froid" => 0x6C7A89,
        _ => 0x1F3D73,
    };
    json!({
        "title": format!("{}, {} · {:.0} €", v.nom, v.pays, o.prix + bagages),
        "url": if o.lien.is_empty() { skyscanner(o, p.voyageurs) } else { o.lien.clone() },
        "description": lignes.join("\n"),
        "color": couleur,
        "footer": { "text": format!("Vol Scanner · {}", o.source) },
    })
}

pub async fn envoyer(app: &App, texte: &str, embeds: Vec<Value>) -> Result<()> {
    let url = app.reglage("discord_webhook");
    let ok = ["https://discord.com/api/webhooks/", "https://discordapp.com/api/webhooks/", "https://ptb.discord.com/api/webhooks/", "https://canary.discord.com/api/webhooks/"]
        .iter()
        .any(|d| url.starts_with(d));
    if !ok {
        bail!("adresse de webhook Discord invalide");
    }
    let lots: Vec<Vec<Value>> = if embeds.is_empty() { vec![vec![]] } else { embeds.chunks(10).map(|c| c.to_vec()).collect() };
    for (i, lot) in lots.into_iter().enumerate() {
        let corps = json!({
            "username": "Vol Scanner",
            "content": if i == 0 { texte } else { "" },
            "embeds": lot,
        });
        let r = app.http.post(&url).json(&corps).send().await?;
        if !r.status().is_success() {
            bail!("Discord a répondu {}", r.status());
        }
    }
    Ok(())
}
