//! Agent 24 h/24 : toutes les N heures, relance chaque veille encore d'actualité (départ pas encore passé).
//! Il tourne sur le serveur tant qu'on ne l'arrête pas, même après un redémarrage.

use crate::modele::Params;
use crate::{recherche, Etat};
use std::time::Duration;

pub async fn boucle(app: Etat) {
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        if app.reglage("agent_actif") != "1" {
            continue;
        }
        let heures = app.nombre("agent_intervalle_h", 3.0).max(0.5);
        let dernier: i64 = app.reglage("agent_dernier_passage").parse().unwrap_or(0);
        let maintenant = chrono::Utc::now().timestamp();
        if maintenant - dernier < (heures * 3600.0) as i64 {
            continue;
        }
        let _ = app.db.ecrire_reglage("agent_dernier_passage", &maintenant.to_string());
        passage(&app).await;
    }
}

async fn passage(app: &Etat) {
    let aujourdhui = chrono::Local::now().date_naive();
    let veilles = match app.db.veilles() {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("Agent : {e:#}");
            return;
        }
    };
    tracing::info!("Agent : passage sur {} veille(s)", veilles.len());
    for r in veilles {
        let encore = serde_json::from_value::<Params>(r.params.clone())
            .map(|p| p.depart_au >= aujourdhui)
            .unwrap_or(false);
        if !encore {
            let _ = app.db.statut(r.id, "expiree", "Dates de départ passées : veille terminée");
            continue;
        }
        recherche::executer(app, r.id, false).await;
    }
}
