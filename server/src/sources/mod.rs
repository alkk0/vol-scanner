//! Sources de prix de vols, toutes interrogées en même temps :
//! - Kiwi.com : accès public officiel (mcp.kiwi.com, sans clé), presque toutes les compagnies.
//! - Skiplagged : accès public officiel (mcp.skiplagged.com, sans clé), un prix par destination.
//! - Google Flights : par SerpApi (clé gratuite, 250 recherches par mois).
//! - Aviasales (Travelpayouts) : API officielle, gratuite avec un jeton ; prix vus ces derniers jours.
//!
//! Skyscanner, Kayak et Trip.com n'ont pas d'accès ouvert aux particuliers et bloquent les robots :
//! l'interface propose seulement des liens de recherche préremplis.

pub mod aviasales;
pub mod google;
pub mod kiwi;
pub mod mcp;
pub mod skiplagged;

/// Identifiant dans les paramètres, nom affiché. L'ordre sert de priorité à prix égal.
pub const SOURCES: &[(&str, &str)] = &[
    ("google", "Google Flights"),
    ("kiwi", "Kiwi.com"),
    ("aviasales", "Aviasales"),
    ("skiplagged", "Skiplagged"),
];

/// Codes de Ryanair et de ses filiales.
pub const RYANAIR: &[&str] = &["FR", "RK", "RR", "AL"];

pub fn rang(source: &str) -> usize {
    SOURCES.iter().position(|(_, n)| *n == source).unwrap_or(SOURCES.len())
}
