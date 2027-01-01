// Vol Scanner : application de bureau. Elle affiche l'interface du serveur (dossier server/ui) et fait
// les appels réseau en Rust : l'interface web ne parle jamais directement au serveur.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

#[derive(Serialize, Deserialize, Default, Clone)]
struct Config {
    serveur: String,
    jeton: String,
}

fn chemin_config(app: &AppHandle) -> Result<PathBuf, String> {
    let dossier = app.path().app_config_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dossier).map_err(|e| e.to_string())?;
    Ok(dossier.join("config.json"))
}

fn charger(app: &AppHandle) -> Config {
    chemin_config(app)
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[tauri::command]
fn lire_config(app: AppHandle) -> Config {
    charger(&app)
}

#[tauri::command]
fn ecrire_config(app: AppHandle, config: Config) -> Result<(), String> {
    let texte = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    fs::write(chemin_config(&app)?, texte).map_err(|e| e.to_string())
}

/// Appel à l'API du serveur. `chemin` ressemble à "recherches" ou "recherches/12", `requete` à "q=maroc".
#[tauri::command]
async fn api(
    app: AppHandle,
    methode: String,
    chemin: String,
    requete: Option<String>,
    corps: Option<Value>,
) -> Result<Value, String> {
    let config = charger(&app);
    if config.serveur.trim().is_empty() {
        return Err("Adresse du serveur non configurée (onglet Connexion)".into());
    }
    let mut u = reqwest::Url::parse(config.serveur.trim().trim_end_matches('/'))
        .map_err(|_| "Adresse du serveur invalide".to_string())?;
    u.path_segments_mut()
        .map_err(|_| "Adresse du serveur invalide".to_string())?
        .pop_if_empty()
        .push("api")
        .extend(chemin.split('/').filter(|s| !s.is_empty()));
    if let Some(q) = requete.filter(|q| !q.is_empty()) {
        u.set_query(Some(&q));
    }
    let methode = reqwest::Method::from_bytes(methode.to_uppercase().as_bytes()).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.request(methode, u);
    if !config.jeton.trim().is_empty() {
        req = req.bearer_auth(config.jeton.trim());
    }
    if let Some(c) = corps {
        req = req.json(&c);
    }
    let rep = req.send().await.map_err(|e| format!("Serveur injoignable ({e})"))?;
    let statut = rep.status();
    if statut.as_u16() == 401 {
        return Err("Jeton refusé par le serveur (onglet Connexion)".into());
    }
    let texte = rep.text().await.unwrap_or_default();
    let valeur: Value = serde_json::from_str(&texte).unwrap_or(Value::Null);
    if !statut.is_success() {
        let message = valeur["erreur"].as_str().map(|s| s.to_string()).unwrap_or(texte);
        return Err(message);
    }
    Ok(valeur)
}

/// Ouvre un lien (réservation, comparateur, logement) dans le navigateur par défaut.
#[tauri::command]
fn ouvrir_lien(lien: String) -> Result<(), String> {
    if !(lien.starts_with("https://") || lien.starts_with("http://")) {
        return Err("Lien refusé".into());
    }
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(&lien).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", &lien]).spawn();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(&lien).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![lire_config, ecrire_config, api, ouvrir_lien])
        .run(tauri::generate_context!())
        .expect("erreur au lancement de Vol Scanner");
}
