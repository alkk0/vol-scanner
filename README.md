# Vol Scanner

Trouve les allers-retours les moins chers au départ d'une ville, vers une destination choisie ou vers toutes. Chaque résultat est complété par la météo du séjour et un budget sur place. Les recherches surveillées sont relancées automatiquement, et l'historique des prix est gardé.

**Outils** · Rust (axum, tokio), SQLite, JavaScript, Tauri pour l'application de bureau, API de vols et de météo

![Résultats d'une recherche](docs/recherche.png)

## Ce qu'il fait

- **Recherche.** Dates précises ou fenêtre de départ avec une durée, escales, bagages, climat, budget, compagnies et pays à exclure.
- **Résultats.** Une carte par ville, avec le meilleur prix de chaque compagnie, la météo et le coût du séjour. Filtres et tris sans relancer la recherche.
- **Veille.** Une recherche surveillée est relancée toutes les quelques heures. Une alerte Discord part si un prix baisse d'au moins 5 % et 5 €, ou si une nouvelle destination apparaît.

## Le chemin des données

1. **Collecte.** Toutes les sources sont interrogées en même temps, chacune avec sa limite de débit.
2. **Mise au même format.** Chaque source a ses propres champs, devises et codes. Tout est converti dans un seul modèle de vol.
3. **Nettoyage.** Doublons entre vendeurs regroupés, correspondances non garanties et billets « ville cachée » écartés.
4. **Enrichissement.** Météo, frais de bagages estimés selon la compagnie, budget par pays.
5. **Stockage.** SQLite garde les prix relevés à chaque passage, ce qui permet de tracer l'évolution d'un prix.

## Sources

| Source | Clé | Ce qu'elle apporte |
|---|---|---|
| Kiwi.com | aucune | accès public officiel, la plupart des compagnies, horaires et bagages |
| Skiplagged | aucune | accès public officiel, utile pour les vols lointains |
| Google Flights par SerpApi | gratuite | toutes les compagnies, quota mensuel limité |
| Aviasales | gratuite | prix trouvés récemment par d'autres voyageurs |
| Open-Meteo | aucune | prévision à moins de 15 jours, sinon mêmes dates les deux années précédentes |
| Groq | gratuite | budget sur place et idées de visite, facultatif |

Kiwi ne rend que 15 vols par demande, les moins chers, donc presque toujours la même compagnie. Le programme pose donc plusieurs questions (vols directs, puis par groupes de compagnies) et réunit les réponses.

## Limites

- Les prix changent vite : il faut vérifier sur le site du vendeur avant d'acheter.
- Le budget sur place et les frais de bagages sont des estimations.
- Le jeton d'accès circule en HTTP simple. Il faut ajouter du HTTPS avant de l'utiliser sur un réseau public.

## Lancer

```bash
cd server
cargo run --release      # puis ouvrir http://127.0.0.1:8004
```

Les clés facultatives se règlent dans l'onglet Réglages et restent dans la base locale. Pour une veille continue, `server/install.sh` installe le programme comme service sur un serveur Linux. Application de bureau : `cargo tauri build` dans `app/src-tauri`.
