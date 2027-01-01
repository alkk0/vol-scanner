//! Vol Scanner : serveur (API + interface web). Trouve les allers-retours les moins chers depuis Marseille
//! (ou ailleurs), ajoute la météo du séjour et un budget sur place, et surveille les prix 24 h/24.

mod agent;
mod couts;
mod db;
mod discord;
mod ia;
mod lieux;
mod meteo;
mod modele;
mod recherche;
mod sources;

use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use modele::{Frais, Params};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub struct App {
    pub db: db::Db,
    pub http: reqwest::Client,
    pub lieux: lieux::Lieux,
    pub jeton: String,
    /// Une seule recherche à la fois.
    pub file: tokio::sync::Semaphore,
}

pub type Etat = Arc<App>;

/// Valeurs par défaut des réglages (la base, puis .env, puis ceci).
const DEFAUTS: &[(&str, &str)] = &[
    ("aviasales_marche", "fr"),
    ("ia_url", "groq"),
    ("ia_modele", "openai/gpt-oss-120b,openai/gpt-oss-20b,qwen/qwen3-32b"),
    ("agent_intervalle_h", "3"),
    ("frais_cabine_lowcost", "25"),
    ("frais_soute_lowcost", "35"),
    ("frais_cabine_classique", "0"),
    ("frais_soute_classique", "30"),
    ("alerte_baisse_pct", "5"),
];

/// Réglages modifiables depuis l'application.
const MODIFIABLES: &[&str] = &[
    "aviasales_jeton",
    "aviasales_marche",
    "ia_cle",
    "ia_url",
    "ia_modele",
    "discord_webhook",
    "agent_intervalle_h",
    "frais_cabine_lowcost",
    "frais_soute_lowcost",
    "frais_cabine_classique",
    "frais_soute_classique",
    "alerte_baisse_pct",
    "serpapi_cle",
];
const SECRETS: &[&str] = &["aviasales_jeton", "ia_cle", "discord_webhook", "serpapi_cle"];

impl App {
    pub fn reglage(&self, cle: &str) -> String {
        if let Some(v) = self.db.reglage(cle) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
        let var = match cle {
            "aviasales_jeton" => "TRAVELPAYOUTS_JETON",
            "serpapi_cle" => "SERPAPI_CLE",
            "ia_cle" => "IA_CLE",
            "ia_url" => "IA_URL",
            "ia_modele" => "IA_MODELE",
            "discord_webhook" => "DISCORD_WEBHOOK",
            _ => "",
        };
        if !var.is_empty() {
            if let Ok(v) = std::env::var(var) {
                if !v.trim().is_empty() {
                    return v.trim().to_string();
                }
            }
        }
        DEFAUTS.iter().find(|(k, _)| *k == cle).map(|(_, v)| v.to_string()).unwrap_or_default()
    }

    pub fn nombre(&self, cle: &str, defaut: f64) -> f64 {
        self.reglage(cle).replace(',', ".").trim().parse().unwrap_or(defaut)
    }

    pub fn frais(&self) -> Frais {
        Frais {
            cabine_lowcost: self.nombre("frais_cabine_lowcost", 25.0),
            soute_lowcost: self.nombre("frais_soute_lowcost", 35.0),
            cabine_classique: self.nombre("frais_cabine_classique", 0.0),
            soute_classique: self.nombre("frais_soute_classique", 30.0),
        }
    }
}

// ---------------------------------------------------------------- erreurs

struct Erreur(StatusCode, String);

impl IntoResponse for Erreur {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "erreur": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for Erreur {
    fn from(e: anyhow::Error) -> Self {
        Erreur(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
    }
}

fn requete_invalide(m: impl Into<String>) -> Erreur {
    Erreur(StatusCode::BAD_REQUEST, m.into())
}

type Rep = Result<Json<Value>, Erreur>;

// ---------------------------------------------------------------- démarrage

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "vol_scanner=info,warn".into()),
        )
        .init();
    let dossier = PathBuf::from(std::env::var("VS_DONNEES").unwrap_or_else(|_| "donnees".into()));
    std::fs::create_dir_all(&dossier)?;
    let http = reqwest::Client::builder()
        .user_agent(concat!("vol-scanner/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(40))
        .gzip(true)
        .build()?;
    let lieux = lieux::Lieux::charger(&http, &dossier).await;
    let db = db::Db::ouvrir(&dossier.join("vol_scanner.db"))?;
    let jeton = std::env::var("JETON").unwrap_or_default().trim().to_string();
    if jeton.is_empty() {
        tracing::warn!("Pas de JETON dans .env : l'API est ouverte, à n'utiliser qu'en local");
    }
    let app: Etat = Arc::new(App { db, http, lieux, jeton, file: tokio::sync::Semaphore::new(1) });
    tokio::spawn(agent::boucle(app.clone()));

    let api = Router::new()
        .route("/etat", get(etat))
        .route("/reglages", get(lire_reglages).put(ecrire_reglages))
        .route("/discord/test", post(test_discord))
        .route("/google", post(verifier_google))
        .route("/google/quota", get(quota_google))
        .route("/agent", post(piloter_agent))
        .route("/lieux", get(suggerer_lieux))
        .route("/recherches", get(liste_recherches).post(creer_recherche))
        .route("/recherches/{id}", get(detail_recherche).put(modifier_recherche).delete(supprimer_recherche))
        .route("/recherches/{id}/relancer", post(relancer_recherche))
        .route("/recherches/{id}/historique", get(historique))
        .route("/recherches/{id}/conseil", post(conseil))
        .route_layer(middleware::from_fn_with_state(app.clone(), verifier_jeton));

    let routes = Router::new()
        .route("/", get(|| async { page(include_str!("../ui/index.html"), "text/html; charset=utf-8") }))
        .route("/app.js", get(|| async { page(include_str!("../ui/app.js"), "text/javascript; charset=utf-8") }))
        .route("/style.css", get(|| async { page(include_str!("../ui/style.css"), "text/css; charset=utf-8") }))
        .route("/icone.svg", get(|| async { page(include_str!("../ui/icone.svg"), "image/svg+xml") }))
        .nest("/api", api)
        .with_state(app);

    let adresse = std::env::var("VS_ADRESSE").unwrap_or_else(|_| "127.0.0.1:8004".into());
    let ecoute = tokio::net::TcpListener::bind(&adresse).await?;
    tracing::info!("Vol Scanner prêt sur http://{adresse}");
    axum::serve(ecoute, routes).await?;
    Ok(())
}

fn page(contenu: &'static str, genre: &'static str) -> Response {
    ([(header::CONTENT_TYPE, genre), (header::CACHE_CONTROL, "no-cache")], contenu).into_response()
}

async fn verifier_jeton(State(app): State<Etat>, req: Request, next: Next) -> Response {
    if !app.jeton.is_empty() {
        let donne = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        if donne != app.jeton {
            return Erreur(StatusCode::UNAUTHORIZED, "Jeton manquant ou faux".into()).into_response();
        }
    }
    next.run(req).await
}

// ---------------------------------------------------------------- état, réglages, agent

fn horodatage(t: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
}

async fn etat(State(app): State<Etat>) -> Rep {
    let actif = app.reglage("agent_actif") == "1";
    let h = app.nombre("agent_intervalle_h", 3.0).max(0.5);
    let dernier: i64 = app.reglage("agent_dernier_passage").parse().unwrap_or(0);
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "agent_actif": actif,
        "intervalle_h": h,
        "dernier_passage": if dernier > 0 { horodatage(dernier) } else { None },
        "prochain_passage": if actif && dernier > 0 { horodatage(dernier + (h * 3600.0) as i64) } else { None },
        "aviasales": !app.reglage("aviasales_jeton").is_empty(),
        "google": !app.reglage("serpapi_cle").is_empty(),
        "ia": ia::configuree(&app),
        "discord": !app.reglage("discord_webhook").is_empty(),
        "veilles": app.db.veilles()?.len(),
        "en_cours": app.db.en_cours(),
        "villes_connues": app.lieux.villes.len(),
    })))
}

fn masque(v: &str) -> String {
    let n = v.chars().count();
    format!("••••{}", v.chars().skip(n.saturating_sub(4)).collect::<String>())
}

async fn lire_reglages(State(app): State<Etat>) -> Rep {
    let mut m = serde_json::Map::new();
    for k in MODIFIABLES {
        let v = app.reglage(k);
        let v = if SECRETS.contains(k) && !v.is_empty() { masque(&v) } else { v };
        m.insert(k.to_string(), json!(v));
    }
    Ok(Json(Value::Object(m)))
}

async fn ecrire_reglages(State(app): State<Etat>, Json(corps): Json<HashMap<String, Value>>) -> Rep {
    for (k, v) in corps {
        if !MODIFIABLES.contains(&k.as_str()) {
            continue;
        }
        let s = match v {
            Value::String(s) => s,
            Value::Number(n) => n.to_string(),
            Value::Null => String::new(),
            _ => continue,
        };
        let s = s.trim();
        if s.starts_with("••••") {
            continue; // secret affiché masqué, non modifié
        }
        app.db.ecrire_reglage(&k, s)?;
    }
    lire_reglages(State(app)).await
}

async fn test_discord(State(app): State<Etat>) -> Rep {
    discord::envoyer(&app, "✈️ Test de Vol Scanner : les alertes de tes veilles arriveront dans ce salon.", vec![])
        .await
        .map_err(|e| requete_invalide(format!("{e:#}")))?;
    Ok(Json(json!({ "ok": true })))
}

async fn verifier_google(State(app): State<Etat>, Json(d): Json<sources::google::Demande>) -> Rep {
    let r = sources::google::verifier(&app.http, &app.reglage("serpapi_cle"), &d)
        .await
        .map_err(|e| requete_invalide(format!("{e:#}")))?;
    Ok(Json(r))
}

async fn quota_google(State(app): State<Etat>) -> Rep {
    let cle = app.reglage("serpapi_cle");
    let reste = if cle.is_empty() { None } else { sources::google::reste(&app.http, &cle).await };
    Ok(Json(json!({ "reste": reste })))
}

#[derive(Deserialize)]
struct CorpsAgent {
    actif: bool,
    intervalle_h: Option<f64>,
}

async fn piloter_agent(State(app): State<Etat>, Json(c): Json<CorpsAgent>) -> Rep {
    if let Some(h) = c.intervalle_h {
        app.db.ecrire_reglage("agent_intervalle_h", &h.clamp(0.5, 48.0).to_string())?;
    }
    app.db.ecrire_reglage("agent_actif", if c.actif { "1" } else { "0" })?;
    if c.actif {
        // Premier passage dans les 30 secondes.
        app.db.ecrire_reglage("agent_dernier_passage", "0")?;
    }
    etat(State(app)).await
}

async fn suggerer_lieux(State(app): State<Etat>, Query(q): Query<HashMap<String, String>>) -> Rep {
    Ok(Json(json!(app.lieux.suggerer(q.get("q").map(|s| s.as_str()).unwrap_or("")))))
}

// ---------------------------------------------------------------- recherches

fn nom_auto(p: &Params) -> String {
    let dest = if p.destinations.is_empty() { "Partout".to_string() } else { p.destinations.join(", ") };
    let mut climats = String::new();
    if !p.climats.is_empty() {
        climats = format!(" ({})", p.climats.join(", "));
    }
    format!(
        "{dest}{climats} · {} → {}",
        p.depart_du.format("%d/%m"),
        p.fenetre_retour().1.format("%d/%m")
    )
}

fn lire_params(v: &Value) -> Result<Params, Erreur> {
    let mut p: Params =
        serde_json::from_value(v.clone()).map_err(|e| requete_invalide(format!("Paramètres invalides ({e})")))?;
    p.normaliser().map_err(requete_invalide)?;
    Ok(p)
}

async fn liste_recherches(State(app): State<Etat>) -> Rep {
    Ok(Json(json!(app.db.recherches()?)))
}

#[derive(Deserialize)]
struct NouvelleRecherche {
    nom: Option<String>,
    params: Value,
    #[serde(default)]
    veille: bool,
}

async fn creer_recherche(State(app): State<Etat>, Json(c): Json<NouvelleRecherche>) -> Rep {
    let p = lire_params(&c.params)?;
    let nom = c.nom.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| nom_auto(&p));
    let id = app.db.creer_recherche(&nom, &serde_json::to_value(&p).map_err(anyhow::Error::from)?, c.veille)?;
    recherche::lancer(app.clone(), id);
    Ok(Json(json!({ "id": id })))
}

async fn detail_recherche(State(app): State<Etat>, Path(id): Path<i64>) -> Rep {
    let r = app.db.recherche(id)?.ok_or_else(|| Erreur(StatusCode::NOT_FOUND, "Recherche introuvable".into()))?;
    let (offres, villes) = app.db.resultats(id)?;
    Ok(Json(json!({ "recherche": r, "offres": offres, "villes": villes, "frais": app.frais() })))
}

#[derive(Deserialize)]
struct ModifRecherche {
    nom: Option<String>,
    veille: Option<bool>,
    params: Option<Value>,
}

async fn modifier_recherche(State(app): State<Etat>, Path(id): Path<i64>, Json(c): Json<ModifRecherche>) -> Rep {
    let params = match &c.params {
        Some(v) => Some(serde_json::to_value(lire_params(v)?).map_err(anyhow::Error::from)?),
        None => None,
    };
    app.db.modifier_recherche(id, c.nom.as_deref(), c.veille, params.as_ref())?;
    Ok(Json(json!(app.db.recherche(id)?)))
}

async fn supprimer_recherche(State(app): State<Etat>, Path(id): Path<i64>) -> Rep {
    app.db.supprimer_recherche(id)?;
    Ok(Json(json!({ "ok": true })))
}

async fn relancer_recherche(State(app): State<Etat>, Path(id): Path<i64>) -> Rep {
    let r = app.db.recherche(id)?.ok_or_else(|| Erreur(StatusCode::NOT_FOUND, "Recherche introuvable".into()))?;
    if r.statut == "en_cours" {
        return Err(requete_invalide("Cette recherche est déjà en cours"));
    }
    recherche::lancer(app.clone(), id);
    Ok(Json(json!({ "ok": true })))
}

async fn historique(State(app): State<Etat>, Path(id): Path<i64>, Query(q): Query<HashMap<String, String>>) -> Rep {
    let ville = q.get("ville").cloned().unwrap_or_default();
    let points: Vec<Value> = app
        .db
        .historique_ville(id, &ville)?
        .into_iter()
        .map(|(quand, prix)| json!({ "quand": quand, "prix": prix }))
        .collect();
    Ok(Json(json!(points)))
}

#[derive(Deserialize)]
struct CorpsConseil {
    lignes: Vec<String>,
    #[serde(default)]
    contexte: String,
}

async fn conseil(State(app): State<Etat>, Path(_id): Path<i64>, Json(c): Json<CorpsConseil>) -> Rep {
    if c.lignes.is_empty() {
        return Err(requete_invalide("Aucune offre à comparer"));
    }
    let systeme = "Tu conseilles un étudiant marseillais qui cherche un voyage pas cher. Tu réponds en français, \
simplement, sans titres ni tableaux, en 150 mots au plus.";
    let demande = format!(
        "{}\n\nVoici les meilleures offres trouvées (prix du vol aller-retour par personne, météo moyenne pendant le séjour, \
budget total estimé avec logement, repas et activités) :\n{}\n\nRecommande 2 ou 3 choix en expliquant pourquoi \
(prix, météo, durée, escales, intérêt de la destination), et signale un piège éventuel (horaires, aéroport éloigné, escale longue).",
        c.contexte,
        c.lignes.iter().take(25).cloned().collect::<Vec<_>>().join("\n")
    );
    let texte = ia::demander(&app, systeme, &demande, 1500, false)
        .await
        .map_err(|e| requete_invalide(format!("{e:#}")))?;
    Ok(Json(json!({ "texte": texte })))
}
