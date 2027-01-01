'use strict';
// Vol Scanner : interface. La même page sert dans le navigateur (servie par le serveur) et dans
// l'application de bureau Tauri (qui fait les appels réseau en Rust).

const TAURI = !!(window.__TAURI__ && window.__TAURI__.core);
const $ = (s, el = document) => el.querySelector(s);
const $$ = (s, el = document) => [...el.querySelectorAll(s)];
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const euros = x => (x == null || isNaN(x)) ? '–' : Math.round(x).toLocaleString('fr-FR') + ' €';
const norm = s => String(s ?? '').normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
const texteErreur = e => (e && e.message) || String(e);

// ------------------------------------------------------------------ API

async function api(methode, chemin, corps) {
  if (TAURI) {
    const [c, q] = chemin.split('?');
    try {
      return await window.__TAURI__.core.invoke('api', { methode, chemin: c, requete: q || null, corps: corps ?? null });
    } catch (e) {
      if (String(e).includes('Jeton refusé') || String(e).includes('non configurée')) montrer('connexion');
      throw new Error(String(e));
    }
  }
  const entetes = { 'Content-Type': 'application/json' };
  if (localStorage.vsJeton) entetes.Authorization = 'Bearer ' + localStorage.vsJeton;
  const r = await fetch('api/' + chemin, { method: methode, headers: entetes, body: corps !== undefined ? JSON.stringify(corps) : undefined });
  let d = null;
  try { d = await r.json(); } catch { /* corps vide */ }
  if (r.status === 401) { montrer('connexion'); throw new Error('Jeton refusé : renseigne-le dans Connexion'); }
  if (!r.ok) throw new Error((d && d.erreur) || ('Erreur ' + r.status));
  return d;
}

let minuterieToast = null;
function toast(msg, ms = 4500) {
  const t = $('#toast');
  t.textContent = msg;
  t.hidden = false;
  clearTimeout(minuterieToast);
  minuterieToast = setTimeout(() => { t.hidden = true; }, ms);
}

// Liens externes : navigateur par défaut (dans l'application de bureau, via Rust).
document.addEventListener('click', e => {
  const a = e.target.closest('a[data-ext]');
  if (!a || !TAURI) return;
  e.preventDefault();
  window.__TAURI__.core.invoke('ouvrir_lien', { lien: a.href }).catch(err => toast(String(err)));
});

// ------------------------------------------------------------------ dates

const JOURS = ['dim.', 'lun.', 'mar.', 'mer.', 'jeu.', 'ven.', 'sam.'];
const MOIS = ['janv.', 'févr.', 'mars', 'avr.', 'mai', 'juin', 'juil.', 'août', 'sept.', 'oct.', 'nov.', 'déc.'];
function dateFr(s, avecHeure = true) {
  if (!s) return '';
  const [d, h] = s.split('T');
  const [y, m, j] = d.split('-').map(Number);
  const dt = new Date(y, m - 1, j);
  let t = `${JOURS[dt.getDay()]} ${j} ${MOIS[m - 1]}`;
  if (avecHeure && h && h.slice(0, 5) !== '00:00') t += ' ' + h.slice(0, 5).replace(':', 'h');
  return t;
}
const jour = s => (s || '').slice(0, 10);
const aujourdhui = () => { const d = new Date(); return new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().slice(0, 10); };
const ajouterJours = (iso, n) => { const d = new Date(iso + 'T00:00:00Z'); d.setUTCDate(d.getUTCDate() + n); return d.toISOString().slice(0, 10); };
const ecartJours = (a, b) => Math.round((new Date(b + 'T00:00:00Z') - new Date(a + 'T00:00:00Z')) / 864e5);
const court = iso => { const [, m, j] = (iso || '').split('-'); return `${j}/${m}`; };
function quand(horodatage) {
  if (!horodatage) return '';
  const t = new Date(horodatage.replace(' ', 'T'));
  const min = Math.round((Date.now() - t) / 60000);
  if (isNaN(min)) return horodatage;
  if (min < 1) return "à l'instant";
  if (min < 60) return `il y a ${min} min`;
  if (min < 24 * 60) return `il y a ${Math.round(min / 60)} h`;
  return `le ${court(horodatage.slice(0, 10))} à ${horodatage.slice(11, 16).replace(':', 'h')}`;
}

// ------------------------------------------------------------------ navigation et état

function montrer(vue) {
  $$('nav button').forEach(b => b.classList.toggle('actif', b.dataset.vue === vue));
  $$('.vue').forEach(v => v.classList.toggle('visible', v.id === 'vue-' + vue));
  if (vue === 'veilles') chargerListe();
  if (vue === 'reglages') chargerReglages();
  if (vue === 'connexion') chargerConnexion();
}
$$('nav button').forEach(b => { b.onclick = () => montrer(b.dataset.vue); });

let ETAT = null;
async function rafraichirEtat() {
  const el = $('#etat-agent');
  try {
    ETAT = await api('GET', 'etat');
    if (ETAT.agent_actif) {
      el.className = 'etat ok';
      el.innerHTML = `Agent actif, ${pluriel(ETAT.veilles, 'veille')}` +
        (ETAT.prochain_passage ? `<br>Prochain passage à ${esc(ETAT.prochain_passage.slice(11).replace(':', 'h'))}` : '<br>Passage imminent');
    } else {
      el.className = 'etat pause';
      el.innerHTML = `Agent arrêté, ${pluriel(ETAT.veilles, 'veille')}`;
    }
    dessinerSources();
  } catch {
    el.className = 'etat ko';
    el.textContent = 'Serveur injoignable';
  }
}

// ------------------------------------------------------------------ sources de prix

const SOURCES = [
  { id: 'kiwi', nom: 'Kiwi.com', texte: 'Presque toutes les compagnies : Transavia, easyJet, Volotea, Vueling, Air France, Royal Air Maroc…' },
  { id: 'skiplagged', nom: 'Skiplagged', texte: 'Le meilleur prix par ville, utile pour les destinations lointaines' },
  { id: 'google', nom: 'Google Flights', texte: 'Toutes les compagnies, avec une clé gratuite', cle: 'google' },
  { id: 'aviasales', nom: 'Aviasales', texte: 'Prix vus ces derniers jours, avec un jeton gratuit', cle: 'aviasales' },
];
let sourcesRefusees = new Set();
const prete = s => !s.cle || (ETAT && ETAT[s.cle]);
function dessinerSources() {
  $('#f-sources').innerHTML = SOURCES.map(s => `<label class="case" title="${esc(s.texte)}"><input type="checkbox" value="${s.id}"${sourcesRefusees.has(s.id) || !prete(s) ? '' : ' checked'}${prete(s) ? '' : ' disabled'}> ${s.nom}${prete(s) ? '' : ' <small>(clé dans Réglages)</small>'}</label>`).join('');
  $$('#f-sources input').forEach(c => { c.onchange = () => { c.checked ? sourcesRefusees.delete(c.value) : sourcesRefusees.add(c.value); }; });
  $('#r-sources').innerHTML = SOURCES.map(s => `<div><b>${s.nom}</b><span>${esc(s.texte)}</span><em class="${prete(s) ? '' : 'non'}">${prete(s) ? 'prêt' : 'clé à ajouter'}</em></div>`).join('');
}

// ------------------------------------------------------------------ formulaire

const DEST = [];
const RAPIDES = ['Maroc', 'Canaries', 'Portugal', 'Espagne', 'Tunisie', 'Égypte', 'Cap-Vert', 'Grèce'];

function dessinerTags() {
  $$('#dest-tags .tag').forEach(t => t.remove());
  const input = $('#f-dest');
  DEST.forEach((d, i) => {
    const s = document.createElement('span');
    s.className = 'tag';
    s.innerHTML = `${esc(d)}<button type="button" title="Retirer">×</button>`;
    s.querySelector('button').onclick = () => { DEST.splice(i, 1); dessinerTags(); };
    input.before(s);
  });
}
function ajouterDest(v) {
  v = (v || '').trim();
  if (v && !DEST.some(d => norm(d) === norm(v))) DEST.push(v);
  $('#f-dest').value = '';
  $('#suggestions').hidden = true;
  dessinerTags();
}
$('#rapides').innerHTML = RAPIDES.map(r => `<button type="button">${esc(r)}</button>`).join('');
$$('#rapides button').forEach(b => { b.onclick = () => ajouterDest(b.textContent); });
$('#dest-tags').onclick = () => $('#f-dest').focus();

// Pays à exclure
const EXCLUS = [];
const EXCLUS_RAPIDES = ['France', 'Algérie', 'Tunisie', 'Maroc'];
function dessinerExclus() {
  $$('#excl-tags .tag').forEach(t => t.remove());
  EXCLUS.forEach((d, i) => {
    const s = document.createElement('span');
    s.className = 'tag';
    s.innerHTML = `${esc(d)}<button type="button" title="Ne plus exclure">×</button>`;
    s.querySelector('button').onclick = () => { EXCLUS.splice(i, 1); dessinerExclus(); };
    $('#f-excl').before(s);
  });
  $('#excl-rapides').innerHTML = EXCLUS_RAPIDES.filter(r => !EXCLUS.some(d => norm(d) === norm(r))).map(r => `<button type="button">${esc(r)}</button>`).join('');
  $$('#excl-rapides button').forEach(b => { b.onclick = () => ajouterExclu(b.textContent); });
}
function ajouterExclu(v) {
  v = (v || '').trim();
  if (v && !EXCLUS.some(d => norm(d) === norm(v))) EXCLUS.push(v);
  $('#f-excl').value = '';
  dessinerExclus();
}
let minuterieExclus = null;
$('#f-excl').addEventListener('input', () => {
  const q = $('#f-excl').value.trim();
  // Choisi dans la liste proposée : on l'ajoute tout de suite.
  if ($$('#liste-pays option').some(o => o.value === q)) { ajouterExclu(q); return; }
  clearTimeout(minuterieExclus);
  if (q.length < 2) return;
  minuterieExclus = setTimeout(async () => {
    try {
      const l = await api('GET', 'lieux?q=' + encodeURIComponent(q));
      $('#liste-pays').innerHTML = l.filter(s => s.genre === 'pays').map(s => `<option value="${esc(s.valeur)}">`).join('');
    } catch { /* pas de proposition */ }
  }, 160);
});
$('#f-excl').addEventListener('keydown', e => {
  if (e.key === 'Enter' || e.key === ',') { e.preventDefault(); ajouterExclu($('#f-excl').value); }
  else if (e.key === 'Backspace' && !$('#f-excl').value && EXCLUS.length) { EXCLUS.pop(); dessinerExclus(); }
});
$('#excl-tags').onclick = () => $('#f-excl').focus();

let minuterieSugg = null, suggestions = [], suggActive = -1;
$('#f-dest').addEventListener('input', () => {
  clearTimeout(minuterieSugg);
  const q = $('#f-dest').value.trim();
  if (q.length < 2) { $('#suggestions').hidden = true; return; }
  minuterieSugg = setTimeout(async () => {
    try { suggestions = await api('GET', 'lieux?q=' + encodeURIComponent(q)); } catch { suggestions = []; }
    suggActive = suggestions.length ? 0 : -1;
    dessinerSuggestions();
  }, 160);
});
function dessinerSuggestions() {
  const box = $('#suggestions');
  if (!suggestions.length) { box.hidden = true; return; }
  box.innerHTML = suggestions.map((s, i) => `<div data-i="${i}" class="${i === suggActive ? 'actif' : ''}">${esc(s.libelle)}<em>${esc(s.genre)}</em></div>`).join('');
  box.hidden = false;
  $$('div', box).forEach(d => { d.onmousedown = e => { e.preventDefault(); ajouterDest(suggestions[+d.dataset.i].valeur); }; });
}
$('#f-dest').addEventListener('keydown', e => {
  const box = $('#suggestions');
  if (e.key === 'ArrowDown' && !box.hidden) { suggActive = Math.min(suggActive + 1, suggestions.length - 1); dessinerSuggestions(); e.preventDefault(); }
  else if (e.key === 'ArrowUp' && !box.hidden) { suggActive = Math.max(suggActive - 1, 0); dessinerSuggestions(); e.preventDefault(); }
  else if (e.key === 'Enter' || e.key === ',') {
    e.preventDefault();
    if (!box.hidden && suggActive >= 0) ajouterDest(suggestions[suggActive].valeur);
    else ajouterDest($('#f-dest').value);
  } else if (e.key === 'Backspace' && !$('#f-dest').value && DEST.length) { DEST.pop(); dessinerTags(); }
  else if (e.key === 'Escape') box.hidden = true;
});
$('#f-dest').addEventListener('blur', () => setTimeout(() => { $('#suggestions').hidden = true; }, 150));

function segment(id) {
  $$(`#${id} button`).forEach(b => {
    b.onclick = () => {
      $$(`#${id} button`).forEach(x => x.classList.toggle('actif', x === b));
      if (id === 'mode-dates') {
        $('#dates-fixes').hidden = b.dataset.mode !== 'fixes';
        $('#dates-fenetre').hidden = b.dataset.mode !== 'fenetre';
      }
    };
  });
}
segment('mode-dates');
segment('f-escales');
$('#btn-options').onclick = () => {
  const o = $('#options');
  o.hidden = !o.hidden;
  $('#btn-options').setAttribute('aria-expanded', !o.hidden);
};
$$('#f-climats .puce').forEach(b => { b.onclick = () => b.classList.toggle('actif'); });

const nombreOuNull = sel => { const v = $(sel).value.trim(); return v === '' ? null : Number(v); };

function lireFormulaire() {
  if ($('#f-dest').value.trim()) ajouterDest($('#f-dest').value);
  if ($('#f-excl').value.trim()) ajouterExclu($('#f-excl').value);
  const mode = $('#mode-dates .actif').dataset.mode;
  // Une source sans clé reste demandée : elle servira dès que la clé sera ajoutée.
  const sources = SOURCES.filter(s => !sourcesRefusees.has(s.id)).map(s => s.id);
  if (!sources.length) throw new Error('Coche au moins une source');
  const p = {
    origines: $('#f-origines').value.split(/[\s,;]+/).filter(Boolean),
    destinations: [...DEST],
    // Un pays demandé en destination n'est pas exclu.
    pays_exclus: EXCLUS.filter(x => !DEST.some(d => norm(d) === norm(x))),
    sans_ryanair: $('#f-sans-ryanair').checked,
    escales_max: +$('#f-escales .actif').dataset.val,
    bagage_soute: $('#f-soute').checked,
    bagage_cabine: $('#f-cabine').checked,
    climats: $$('#f-climats .puce.actif').map(b => b.dataset.climat),
    voyageurs: +$('#f-voyageurs').value,
    hebergement: $('#f-heberg').value,
    budget_vol: nombreOuNull('#f-budget-vol'),
    budget_total: nombreOuNull('#f-budget-total'),
    sources,
  };
  const auj = aujourdhui();
  if (mode === 'fixes') {
    const a = $('#f-aller').value, r = $('#f-retour').value, f = +$('#f-flex').value;
    if (!a || !r) throw new Error("Choisis les dates d'aller et de retour");
    const n = ecartJours(a, r);
    if (n < 1) throw new Error("Le retour doit être après l'aller");
    Object.assign(p, {
      depart_du: ajouterJours(a, -f), depart_au: ajouterJours(a, f),
      retour_du: ajouterJours(r, -f), retour_au: ajouterJours(r, f),
      nuits_min: Math.max(1, n - 2 * f), nuits_max: n + 2 * f,
    });
  } else {
    const du = $('#f-dep-du').value, au = $('#f-dep-au').value;
    if (!du || !au) throw new Error('Choisis la fenêtre de départ');
    Object.assign(p, { depart_du: du, depart_au: au, retour_du: null, retour_au: null, nuits_min: +$('#f-nuits-min').value || 1, nuits_max: +$('#f-nuits-max').value || 1 });
  }
  if (p.depart_au < auj) throw new Error('Ces dates de départ sont déjà passées');
  if (p.depart_du < auj) p.depart_du = auj;
  return p;
}

const CHAMPS = ['f-origines', 'f-aller', 'f-retour', 'f-flex', 'f-dep-du', 'f-dep-au', 'f-nuits-min', 'f-nuits-max', 'f-voyageurs', 'f-budget-vol', 'f-heberg', 'f-budget-total'];
const CASES = ['f-soute', 'f-cabine', 'f-sans-ryanair'];
function sauverFormulaire() {
  const s = { refusees: [...sourcesRefusees], exclus: EXCLUS, dest: DEST, mode: $('#mode-dates .actif').dataset.mode, escales: $('#f-escales .actif').dataset.val, climats: $$('#f-climats .puce.actif').map(b => b.dataset.climat) };
  CHAMPS.forEach(id => { s[id] = $('#' + id).value; });
  CASES.forEach(id => { s[id] = $('#' + id).checked; });
  localStorage.vsFormulaire = JSON.stringify(s);
}
function restaurerFormulaire() {
  const auj = aujourdhui();
  $('#f-aller').value = ajouterJours(auj, 7);
  $('#f-retour').value = ajouterJours(auj, 14);
  $('#f-dep-du').value = ajouterJours(auj, 7);
  $('#f-dep-au').value = ajouterJours(auj, 10);
  dessinerExclus();
  let s;
  try { s = JSON.parse(localStorage.vsFormulaire || 'null'); } catch { s = null; }
  if (!s) return;
  CHAMPS.forEach(id => { if (s[id] != null) $('#' + id).value = s[id]; });
  CASES.forEach(id => { if (s[id] != null) $('#' + id).checked = s[id]; });
  sourcesRefusees = new Set(s.refusees || []);
  (s.exclus || []).forEach(ajouterExclu);
  if (EXCLUS.length) $('#btn-options').click();
  (s.dest || []).forEach(d => DEST.push(d));
  dessinerTags();
  $$('#mode-dates button').forEach(b => { if (b.dataset.mode === s.mode) b.click(); });
  $$('#f-escales button').forEach(b => { if (b.dataset.val === s.escales) b.click(); });
  $$('#f-climats .puce').forEach(b => b.classList.toggle('actif', (s.climats || []).includes(b.dataset.climat)));
  // Dates passées : on repart de la semaine prochaine.
  if ($('#f-aller').value < auj) { $('#f-aller').value = ajouterJours(auj, 7); $('#f-retour').value = ajouterJours(auj, 14); }
  if ($('#f-dep-au').value < auj) { $('#f-dep-du').value = ajouterJours(auj, 7); $('#f-dep-au').value = ajouterJours(auj, 10); }
}

$('#formulaire').addEventListener('submit', async e => {
  e.preventDefault();
  const err = $('#erreur-formulaire');
  err.hidden = true;
  let p;
  try { p = lireFormulaire(); } catch (x) { err.textContent = texteErreur(x); err.hidden = false; return; }
  sauverFormulaire();
  const btn = $('#btn-chercher');
  btn.disabled = true;
  try {
    const { id } = await api('POST', 'recherches', { params: p, veille: $('#f-veille').checked });
    $('#f-veille').checked = false;
    await ouvrirRecherche(id);
  } catch (x) {
    err.textContent = texteErreur(x);
    err.hidden = false;
  } finally {
    btn.disabled = false;
  }
});

// ------------------------------------------------------------------ résultats

let COURANTE = null; // { recherche, offres, villes, frais }
let VUE = null;
let minuterieSuivi = null;

function initVue(p) {
  VUE = {
    climats: new Set(p.climats || []), escales: p.escales_max ?? 2, soute: !!p.bagage_soute, cabine: !!p.bagage_cabine,
    heberg: p.hebergement || 'hotel', voyageurs: p.voyageurs || 1, budgetVol: p.budget_vol ?? null, budgetTotal: p.budget_total ?? null,
    tmin: p.temp_min ?? null, texte: '', compagnies: new Set(), sansRyanair: !!p.sans_ryanair, toutesCompagnies: false, paysExclus: new Set(),
    groupe: true, tri: 'prix', ouverts: new Set(), choix: {}, conseil: null, limite: 40, google: {},
  };
}

async function ouvrirRecherche(id, suivi = false) {
  if (!suivi) montrer('chercher');
  clearTimeout(minuterieSuivi);
  let d;
  try { d = await api('GET', 'recherches/' + id); } catch (e) { if (!suivi) toast(texteErreur(e)); return; }
  const changement = !COURANTE || COURANTE.recherche.id !== id;
  const etaitEnCours = COURANTE && COURANTE.recherche.id === id && COURANTE.recherche.statut === 'en_cours';
  COURANTE = d;
  localStorage.vsDerniere = id;
  if (changement || !VUE) initVue(d.recherche.params || {});
  dessinerResultats();
  if (d.recherche.statut === 'en_cours') minuterieSuivi = setTimeout(() => ouvrirRecherche(id, true), 1500);
  else if (etaitEnCours) rafraichirEtat();
}

// Bagages pour un aller-retour, sauf ceux que le billet comprend déjà (même calcul que modele.rs).
function fraisBagages(o) {
  const f = COURANTE.frais;
  let t = 0;
  if (VUE.soute && !o.soute_incluse) t += 2 * (o.lowcost ? f.soute_lowcost : f.soute_classique);
  if (VUE.cabine && !o.cabine_incluse) t += 2 * (o.lowcost ? f.cabine_lowcost : f.cabine_classique);
  return t;
}
const prixVol = o => o.prix + fraisBagages(o);

// Même calcul que cout_total dans le serveur (modele.rs).
function budget(o, v) {
  const n = VUE.voyageurs;
  const bag = fraisBagages(o) * n;
  const vol = o.prix * n + bag;
  const c = v && v.couts;
  if (!c) return { vol, bag, total: vol, sansCouts: true };
  const chambres = Math.ceil(n / 2);
  const nuit = VUE.heberg === 'airbnb' ? c.airbnb_nuit * (1 + 0.25 * Math.max(0, n - 1))
    : VUE.heberg === 'auberge' ? c.auberge_nuit * n : c.hotel_nuit * chambres;
  const jours = o.nuits + 1;
  const logement = nuit * o.nuits, repas = jours * n * c.repas_jour, activites = jours * n * c.activites_jour, transport = jours * n * c.transport_jour;
  return { vol, bag, nuit, logement, repas, activites, transport, jours, total: vol + logement + repas + activites + transport };
}

const INCONNUE = 'Compagnie à vérifier';
const compagniesDe = o => (o.compagnie_nom ? o.compagnie_nom.split(' + ') : [INCONNUE]);

/** Offres qui passent les filtres ; `sansCompagnie` sert à compter les compagnies elles-mêmes. */
function offresFiltrees(sansCompagnie = false) {
  const { offres, villes } = COURANTE;
  const t = norm(VUE.texte.trim());
  return offres.filter(o => {
    const v = villes[o.ville_code] || {};
    if (VUE.paysExclus.has(v.code_pays)) return false;
    if (VUE.climats.size && !VUE.climats.has(v.climat)) return false;
    if (VUE.escales < 2 && (o.escales_aller < 0 || o.escales_aller > VUE.escales || o.escales_retour > VUE.escales)) return false;
    if (VUE.tmin != null && v.meteo && v.meteo.tmax < VUE.tmin) return false;
    if (VUE.budgetVol != null && prixVol(o) > VUE.budgetVol) return false;
    if (VUE.budgetTotal != null && budget(o, v).total > VUE.budgetTotal) return false;
    if (!sansCompagnie) {
      const c = compagniesDe(o);
      if (VUE.sansRyanair && c.includes('Ryanair')) return false;
      if (VUE.compagnies.size && !c.every(x => VUE.compagnies.has(x))) return false;
    }
    if (t && !norm(`${v.nom} ${v.pays} ${o.aeroport} ${o.aeroport_nom} ${o.compagnie_nom}`).includes(t)) return false;
    return true;
  });
}

const CLES_TRI = {
  prix: (o) => prixVol(o),
  total: (o, v) => budget(o, v).total,
  chaud: (o, v) => -(v.meteo ? v.meteo.tmax : -99),
  vie: (o, v) => (v.couts ? v.couts.indice_vie : 999),
  date: (o) => o.depart,
  baisse: (o, v) => (v.prix_min_vu != null ? o.prix - v.prix_min_vu : 0),
  duree: (o) => (o.duree_aller || 1e6) + (o.duree_retour || 0),
};

function groupes() {
  const { villes } = COURANTE;
  const liste = offresFiltrees();
  const cle = CLES_TRI[VUE.tri] || CLES_TRI.prix;
  const cmp = (a, b) => { const x = cle(a.o, a.v), y = cle(b.o, b.v); return x < y ? -1 : x > y ? 1 : a.o.prix - b.o.prix; };
  const ville = c => villes[c] || { code: c, nom: c };
  if (!VUE.groupe) return liste.map(o => ({ v: ville(o.ville_code), offres: [o], o })).sort(cmp);
  const m = new Map();
  for (const o of liste) {
    if (!m.has(o.ville_code)) m.set(o.ville_code, []);
    m.get(o.ville_code).push(o);
  }
  const g = [];
  for (const [code, offres] of m) {
    offres.sort((a, b) => prixVol(a) - prixVol(b));
    g.push({ v: ville(code), offres, o: offres.find(o => cleOffre(o) === VUE.choix[code]) || offres[0] });
  }
  return g.sort(cmp);
}
const cleOffre = o => [o.origine, o.aeroport, o.depart, o.retour, o.compagnie_nom, o.prix].join('|');

const drapeau = cp => (cp && cp.length === 2) ? String.fromCodePoint(...[...cp.toUpperCase()].map(c => 127397 + c.charCodeAt(0))) : '';

const lien = {
  skyscanner: (o, n) => `https://www.skyscanner.fr/transport/vols/${o.origine.toLowerCase()}/${o.aeroport.toLowerCase()}/${jour(o.depart).slice(2).replaceAll('-', '')}/${jour(o.retour).slice(2).replaceAll('-', '')}/?adultsv2=${n}&cabinclass=economy&rtn=1`,
  google: (o, n) => `https://www.google.com/travel/flights?q=${encodeURIComponent(`Flights from ${o.origine} to ${o.aeroport} on ${jour(o.depart)} through ${jour(o.retour)} for ${n} adult${n > 1 ? 's' : ''}`)}&curr=EUR&hl=fr`,
  kayak: (o, n) => `https://www.kayak.fr/flights/${o.origine}-${o.aeroport}/${jour(o.depart)}/${jour(o.retour)}${n > 1 ? '/' + n + 'adults' : ''}?sort=price_a`,
  trip: (o, n) => `https://fr.trip.com/flights/showfarefirst?dcity=${o.origine.toLowerCase()}&acity=${o.aeroport.toLowerCase()}&ddate=${jour(o.depart)}&rdate=${jour(o.retour)}&triptype=rt&class=y&quantity=${n}&locale=fr-FR&curr=EUR`,
  booking: (v, o, n) => `https://www.booking.com/searchresults.fr.html?ss=${encodeURIComponent(`${v.nom}, ${v.pays || ''}`)}&checkin=${jour(o.depart)}&checkout=${jour(o.retour)}&group_adults=${n}&no_rooms=${Math.ceil(n / 2)}&group_children=0&order=price`,
  airbnb: (v, o, n) => `https://www.airbnb.fr/s/${encodeURIComponent(`${v.nom}, ${v.pays || ''}`)}/homes?checkin=${jour(o.depart)}&checkout=${jour(o.retour)}&adults=${n}`,
  hostelworld: (v, o, n) => `https://www.hostelworld.com/fr/search?q=${encodeURIComponent(v.nom)}&from=${jour(o.depart)}&to=${jour(o.retour)}&guests=${n}`,
};
/** Accueil des compagnies : le même vol y est parfois un peu moins cher que chez un comparateur. */
const SITES = {
  Ryanair: 'https://www.ryanair.com/fr/fr', Transavia: 'https://www.transavia.com/fr-FR/accueil/', easyJet: 'https://www.easyjet.com/fr', Volotea: 'https://www.volotea.com/fr/', Vueling: 'https://www.vueling.com/fr',
  'Wizz Air': 'https://www.wizzair.com/fr-fr', 'Air France': 'https://wwws.airfrance.fr/', KLM: 'https://www.klm.fr/', 'Royal Air Maroc': 'https://www.royalairmaroc.com/', 'Air Corsica': 'https://www.aircorsica.com/',
  Pegasus: 'https://www.flypgs.com/fr', Iberia: 'https://www.iberia.com/fr/', 'TAP Portugal': 'https://www.flytap.com/fr-fr/', Tunisair: 'https://www.tunisair.com/', 'Air Algérie': 'https://airalgerie.dz/',
};
const a = (url, texte, fort = false) => `<a class="bouton${fort ? ' fort' : ''}" href="${esc(url)}" target="_blank" rel="noopener" data-ext>${esc(texte)}<svg><use href="#i-lien"/></svg></a>`;
const reserver = (source, l, o, n, fort) => (l ? a(l, 'Voir sur ' + source, fort) : source === 'Google Flights' ? a(lien.google(o, n), 'Voir sur Google Flights', fort) : '');

function meteoHtml(v) {
  const m = v.meteo;
  if (!m) return '';
  const titre = (m.source === 'prévision' ? 'Prévision pour le séjour' : 'Mêmes dates les deux années précédentes') + `, pluie ${m.pluie} mm par jour`;
  return `<span class="meteo ${esc(v.climat)}" title="${esc(titre)}">${Math.round(m.tmax)}° le jour</span>, ${Math.round(m.tmin)}° la nuit`;
}

const heureDe = s => { const h = (s || '').split('T')[1]; return h && h.slice(0, 5) !== '00:00' ? h.slice(0, 5) : ''; };
const dureeFr = m => (m ? `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, '0')}` : '');

function trajet(quand, arrivee, escales, via, duree) {
  const plus = arrivee ? ecartJours(jour(quand), jour(arrivee)) : 0;
  const detail = escales < 0 ? 'escales à vérifier'
    : escales === 0 ? '<span class="direct">direct</span>' : `<span title="${esc((via || []).join(', '))}">${escales} escale${escales > 1 ? 's' : ''}${via && via.length ? ' · ' + esc(via.join(', ')) : ''}</span>`;
  return `<div class="trajet"><span class="jour">${esc(dateFr(quand, false))}</span><b>${heureDe(quand) || '…'}</b>
    <div class="ligne-vol">${dureeFr(duree)}<i></i>${detail}</div><b>${heureDe(arrivee)}${plus > 0 ? `<sup title="Arrivée ${plus} jour${plus > 1 ? 's' : ''} plus tard">+${plus}</sup>` : ''}</b></div>`;
}

const meilleurPrix = code => Math.min(...COURANTE.offres.filter(o => o.ville_code === code).map(o => o.prix));

/** Le meilleur prix des autres compagnies vers la même ville. */
function autresCompagnies(g) {
  const vues = new Set([g.o.compagnie_nom]);
  return g.offres.filter(o => !vues.has(o.compagnie_nom) && vues.add(o.compagnie_nom));
}

function carte(g, i) {
  const { v, o } = g;
  const b = budget(o, v);
  const n = VUE.voyageurs;
  const cle = VUE.groupe ? v.code : `${v.code}-${i}`;
  const ouvert = VUE.ouverts.has(cle);
  // L'historique suit le vol le moins cher de la ville : on ne compare que lui.
  const variation = o.prix > meilleurPrix(v.code) + 0.5 ? '' : v.nouvelle ? '<span class="variation baisse">nouvelle destination</span>'
    : v.prix_min_vu != null && o.prix < v.prix_min_vu - 0.5 ? `<span class="variation baisse" title="Meilleur prix vu avant : ${euros(v.prix_min_vu)}">baisse de ${euros(v.prix_min_vu - o.prix)}</span>`
    : v.prix_avant != null && o.prix > v.prix_avant + 0.5 ? `<span class="variation hausse" title="Passage précédent : ${euros(v.prix_avant)}">hausse de ${euros(o.prix - v.prix_avant)}</span>` : '';
  const autres = VUE.groupe ? autresCompagnies(g) : [];
  const depuis = COURANTE.recherche.params.origines.length > 1 ? ' depuis ' + esc(o.origine) : '';
  return `<article class="vol" data-cle="${esc(cle)}">
    <div class="haut" data-action="basculer" role="button" tabindex="0" aria-expanded="${ouvert}">
      <div class="photo"${v.photo && /^https:\/\/images\.kiwi\.com\/[\w/.-]+$/.test(v.photo) ? ` style="background-image:url('${v.photo}')"` : ''}>${v.photo ? '' : '<svg><use href="#i-avion"/></svg>'}</div>
      <div class="lieu"><h3>${esc(v.nom)}</h3><p>${drapeau(v.code_pays)} ${esc(v.pays || '')} · ${esc(o.aeroport)}</p><p>${meteoHtml(v)}</p></div>
      <div class="trajets">
        <div class="compagnie" title="${esc(o.compagnie_nom)}">${esc(o.compagnie_nom || INCONNUE)} <span>· ${o.nuits} nuit${o.nuits > 1 ? 's' : ''}${depuis}</span></div>
        ${trajet(o.depart, o.arrivee_aller, o.escales_aller, o.via_aller, o.duree_aller)}
        ${trajet(o.retour, o.arrivee_retour, o.escales_retour, o.via_retour, o.duree_retour)}
      </div>
      <div class="prix"><b>${euros(prixVol(o))}</b><span>${fraisBagages(o) ? 'bagages compris' : 'aller-retour'}</span>${variation}
        ${b.sansCouts ? '' : `<span title="Vols, logement, repas, activités et transport, pour ${n} pers.">voyage ${euros(b.total)}</span>`}</div>
    </div>
    ${autres.length ? `<div class="autres">Aussi ${autres.slice(0, 4).map(x => `<button type="button" class="puce" data-action="choisir" data-offre="${esc(cleOffre(x))}">${esc(x.compagnie_nom || INCONNUE)} <b>${euros(prixVol(x))}</b></button>`).join('')}${autres.length > 4 ? ` et ${autres.length - 4} de plus` : ''}</div>` : ''}
    ${ouvert ? details(g) : ''}
  </article>`;
}

// Prix du moment sur Google Flights, demandé vol par vol (une recherche du quota gratuit).
const cleGoogle = o => [o.origine, o.aeroport, jour(o.depart), jour(o.retour), VUE.escales].join('|');
function googleHtml(o) {
  const bouton = (t) => `<button type="button" class="secondaire" data-action="google" data-cle-google="${esc(cleGoogle(o))}">${t}</button>`;
  const r = VUE.google[cleGoogle(o)];
  if (!r) return ETAT && !ETAT.google ? '' : bouton('Vérifier le prix sur Google Flights');
  if (r === '…') return '<p class="note">Google Flights cherche…</p>';
  if (r.erreur) return `<p class="note">${esc(r.erreur)}</p>${bouton('Réessayer')}`;
  const niveau = { low: 'bas', typical: 'habituel', high: 'élevé' }[r.niveau];
  const habituel = Array.isArray(r.habituel) && r.habituel.length === 2 ? `, d'habitude ${euros(r.habituel[0])} à ${euros(r.habituel[1])}` : '';
  const lignes = r.vols.map(x => `<tr><td>${esc(x.compagnies)}</td><td>${esc(x.depart)} → ${esc(x.arrivee)}</td>
    <td>${x.escales ? x.escales + ' esc.' : 'direct'}</td><td>${dureeFr(x.duree)}</td><td class="n">${euros(x.prix)}</td></tr>`).join('');
  return `${lignes ? `<table>${lignes}</table>` : '<p class="note">Aucun vol trouvé à ces dates.</p>'}
    <p class="note">${niveau ? `Prix ${niveau} pour ce trajet${habituel}. ` : ''}Horaires de l'aller, prix de l'aller-retour.
    ${String(r.lien).startsWith('https://') ? `<a href="${esc(r.lien)}" target="_blank" rel="noopener" data-ext>Ouvrir sur Google Flights</a>` : ''}</p>`;
}
async function verifierGoogle(cle) {
  if (VUE.google[cle] === '…') return;
  const vue = VUE;
  const [origine, destination, aller, retour, escales] = cle.split('|');
  vue.google[cle] = '…';
  dessinerResultats();
  try {
    vue.google[cle] = await api('POST', 'google', { origine, destination, aller, retour, escales_max: +escales });
  } catch (x) { vue.google[cle] = { erreur: texteErreur(x) }; }
  if (VUE === vue) dessinerResultats();
}

const NOTES_SOURCE = {
  'Kiwi.com': 'Prix du moment chez Kiwi.com, un revendeur. Regarde aussi le site de la compagnie avant de payer.',
  'Google Flights': 'Prix vu sur Google Flights.',
  Skiplagged: 'Prix converti depuis le dollar, à quelques euros près.',
  Aviasales: 'Prix vu ces derniers jours, il a pu bouger.',
};

function details(g) {
  const { v, o, offres } = g;
  const b = budget(o, v);
  const n = VUE.voyageurs;
  const c = v.couts;
  const logements = { hotel: 'Hôtel', airbnb: 'Airbnb', auberge: 'Auberge' };
  const budgetHtml = !c ? '<p class="note">Budget sur place indisponible.</p>' : `<table>
      <tr><td>Vols, ${n} pers.</td><td class="n">${euros(o.prix * n)}</td></tr>
      ${b.bag ? `<tr><td>Bagages, estimation</td><td class="n">${euros(b.bag)}</td></tr>` : ''}
      <tr><td>${logements[VUE.heberg]}, ${o.nuits} nuits à ${euros(b.nuit)}</td><td class="n">${euros(b.logement)}</td></tr>
      <tr><td>Repas, ${b.jours} jours</td><td class="n">${euros(b.repas)}</td></tr>
      <tr><td>Activités et visites</td><td class="n">${euros(b.activites)}</td></tr>
      <tr><td>Transport sur place</td><td class="n">${euros(b.transport)}</td></tr>
      <tr class="total"><td>Total estimé</td><td class="n">${euros(b.total)}</td></tr>
    </table>
    <p class="note">Une nuit coûte environ ${euros(c.hotel_nuit)} à l'hôtel, ${euros(c.airbnb_nuit)} en Airbnb, ${euros(c.auberge_nuit)} en auberge. Coût de la vie : ${Math.round(c.indice_vie)} pour 100 à Marseille (${esc(c.source)}).</p>`;
  const idees = c && (c.a_faire || c.plats || c.quartiers) ? `<section><h4>Sur place</h4>
      ${c.a_faire ? `<p><b>À faire</b> ${esc(c.a_faire)}</p>` : ''}${c.plats ? `<p><b>À goûter</b> ${esc(c.plats)}</p>` : ''}${c.quartiers ? `<p><b>Où loger</b> ${esc(c.quartiers)}</p>` : ''}</section>` : '';
  const ailleurs = (o.ailleurs || []).map(x => reserver(x.source, x.lien, o, n).replace('</a>', '').replace(/(<svg>.*)$/, ` ${euros(x.prix)}$1</a>`)).join('');
  const sites = compagniesDe(o).filter(x => SITES[x]).map(x => a(SITES[x], 'Site de ' + x)).join('');
  const dates = VUE.groupe && offres.length > 1 ? `<section><h4>Tous les vols trouvés vers ${esc(v.nom)}</h4>
    <table class="dates-dispo">${offres.map(x => `<tr data-action="choisir" data-offre="${esc(cleOffre(x))}" class="${x === o ? 'choisie' : ''}">
      <td>${esc(dateFr(x.depart, false))} au ${esc(dateFr(x.retour, false))}</td>
      <td>${esc(x.compagnie_nom || INCONNUE)}</td><td>${x.escales_aller < 0 ? '' : x.escales_aller + x.escales_retour ? (x.escales_aller + x.escales_retour) + ' esc.' : 'direct'}</td>
      <td class="n">${euros(prixVol(x))}</td></tr>`).join('')}</table></section>` : '';
  const historique = COURANTE.recherche.passages > 1 ? `<section><h4>Meilleur prix à chaque passage</h4><div class="courbe-zone" data-ville="${esc(v.code)}"><span class="note">…</span></div></section>` : '';
  return `<div class="details">
    <div>
      <section><h4>Réserver</h4>
        <div class="liens">${reserver(o.source, o.lien, o, n, true)}${ailleurs}${sites}</div>
        <p class="note">${esc(NOTES_SOURCE[o.source] || '')}${o.vols ? ` Vols ${esc(o.vols)}.` : ''}${o.cabine_incluse ? ' Valise cabine comprise.' : ''}${o.soute_incluse ? ' Bagage en soute compris.' : ''}</p></section>
      <section><h4>Comparer la même recherche</h4>
        <div class="liens">${a(lien.google(o, n), 'Google Flights')}${a(lien.skyscanner(o, n), 'Skyscanner')}${a(lien.kayak(o, n), 'Kayak')}${a(lien.trip(o, n), 'Trip.com')}</div>
        <div style="margin-top:9px">${googleHtml(o)}</div></section>
      ${dates}
    </div>
    <div>
      <section><h4>Budget du voyage</h4>${budgetHtml}</section>
      <section><h4>Dormir aux mêmes dates</h4><div class="liens">${a(lien.booking(v, o, n), 'Booking')}${a(lien.airbnb(v, o, n), 'Airbnb')}${a(lien.hostelworld(v, o, n), 'Hostelworld')}</div></section>
      ${idees}${historique}
    </div>
  </div>`;
}

function filtresHtml() {
  const sel = (id, titre, options, val) => `<select id="${id}" aria-label="${titre}">${options.map(([v, t]) => `<option value="${v}"${String(v) === String(val) ? ' selected' : ''}>${t}</option>`).join('')}</select>`;
  // Compagnies présentes, avec leur meilleur prix.
  const m = new Map();
  for (const o of offresFiltrees(true)) for (const c of compagniesDe(o)) {
    const x = m.get(c);
    if (!x || prixVol(o) < x) m.set(c, prixVol(o));
  }
  const toutes = [...m].sort((x, y) => (x[0] === INCONNUE) - (y[0] === INCONNUE) || x[1] - y[1]);
  const visibles = VUE.toutesCompagnies ? toutes : toutes.filter(([c], i) => i < 9 || VUE.compagnies.has(c));
  // Pays présents, pour en retirer un sans relancer la recherche.
  const pays = new Map(COURANTE.offres.map(o => COURANTE.villes[o.ville_code]).filter(v => v && v.code_pays).map(v => [v.code_pays, v.pays]));
  const caches = [...VUE.paysExclus].map(c => `<button type="button" class="puce actif" data-remettre="${esc(c)}" title="Afficher de nouveau">Sans ${esc(pays.get(c) || c)} ×</button>`).join('');
  const choixPays = [...pays].filter(([c]) => !VUE.paysExclus.has(c)).sort((x, y) => x[1].localeCompare(y[1], 'fr'));
  const climats = [['chaud', 'Chaud'], ['doux', 'Doux'], ['frais', 'Frais'], ['froid', 'Froid']];
  return `<div class="filtres">
    <div class="puces" role="group" aria-label="Compagnies">
      <button type="button" class="puce${!VUE.compagnies.size && !VUE.sansRyanair ? ' actif' : ''}" data-compagnie="">Toutes les compagnies</button>
      ${m.has('Ryanair') ? `<button type="button" class="puce${VUE.sansRyanair ? ' actif' : ''}" data-compagnie="sans">Sans Ryanair</button>` : ''}
      ${visibles.map(([c, p]) => `<button type="button" class="puce${VUE.compagnies.has(c) ? ' actif' : ''}" data-compagnie="${esc(c)}" aria-pressed="${VUE.compagnies.has(c)}">${esc(c)} <b>dès ${euros(p)}</b></button>`).join('')}
      ${toutes.length > visibles.length ? `<button type="button" class="discret" data-compagnie="+">${toutes.length - visibles.length} de plus</button>` : ''}
    </div>
    <div>
      <input type="search" id="v-texte" placeholder="Ville, pays ou compagnie" value="${esc(VUE.texte)}">
      ${sel('v-escales', 'Escales', [[2, 'Toutes les escales'], [1, '1 escale max'], [0, 'Direct']], VUE.escales)}
      <div class="puces" style="flex:none">${climats.map(([c, t]) => `<button type="button" class="puce${VUE.climats.has(c) ? ' actif' : ''}" data-filtre-climat="${c}">${t}</button>`).join('')}</div>
      <input type="number" id="v-budget" placeholder="Vol max €" aria-label="Prix maximum du vol" value="${VUE.budgetVol ?? ''}">
    </div>
    <div>
      <label class="case"><input type="checkbox" id="v-cabine"${VUE.cabine ? ' checked' : ''}> Valise cabine</label>
      <label class="case"><input type="checkbox" id="v-soute"${VUE.soute ? ' checked' : ''}> Soute</label>
      ${sel('v-voyageurs', 'Voyageurs', [1, 2, 3, 4, 5, 6].map(x => [x, x + ' voyageur' + (x > 1 ? 's' : '')]), VUE.voyageurs)}
      ${sel('v-pays', 'Exclure un pays', [['', 'Exclure un pays'], ...choixPays.map(([c, n]) => [esc(c), esc(n)])], '')}${caches}
      ${sel('v-heberg', 'Logement', [['hotel', 'Hôtel'], ['airbnb', 'Airbnb'], ['auberge', 'Auberge']], VUE.heberg)}
      <label class="case" style="margin-left:auto"><input type="checkbox" id="v-groupe"${VUE.groupe ? ' checked' : ''}> Une ligne par ville</label>
      ${sel('v-tri', 'Trier par', [['prix', 'Prix du vol'], ['total', 'Prix du voyage complet'], ['duree', 'Durée du vol'], ['chaud', 'Le plus chaud'], ['vie', 'Coût de la vie'], ['date', 'Date de départ'], ['baisse', 'Plus forte baisse']], VUE.tri)}
    </div>
  </div>`;
}

const pluriel = (n, mot) => `${n} ${mot}${n > 1 ? 's' : ''}`;
function sourceTexte(s) {
  if (s.etat === 'attente') return 'en attente';
  if (s.etat === 'en_cours') return 'recherche en cours';
  if (s.etat === 'ignoree') return s.note;
  if (s.etat === 'erreur') return 'pas de réponse : ' + s.note;
  if (!s.offres) return 'aucun vol';
  return `${pluriel(s.offres, 'vol')} vers ${pluriel(s.villes, 'ville')}` + (s.compagnies.length > 1 ? `, ${s.compagnies.length} compagnies` : '');
}

function dessinerResultats() {
  const zone = $('#resultats');
  const r = COURANTE.recherche;
  const enCours = r.statut === 'en_cours';
  const suivi = Array.isArray(r.suivi) ? r.suivi : [];
  const tete = `<div class="tete-res">
      <div><h1>${esc(r.nom)}</h1>
        ${enCours ? '' : `<ul class="sources">${suivi.map(s => `<li class="${esc(s.etat)}" title="${esc(sourceTexte(s))}">${esc(s.source)} ${s.etat === 'fini' ? s.offres : s.etat === 'erreur' ? 'en panne' : 'non utilisé'}</li>`).join('')}</ul>
        <p class="sous">${r.statut === 'fini' ? esc(r.message.split(' · ').filter(x => x.includes('non reconnu')).map(x => x[0].toUpperCase() + x.slice(1) + '. ').join('')) : `<span class="erreur">${esc(r.message)}</span> `}${r.finie_le ? 'Mis à jour ' + esc(quand(r.finie_le)) : ''}</p>`}</div>
      <div class="boutons">
        <label class="interrupteur" title="Relancée régulièrement par le serveur, avec alertes Discord"><input type="checkbox" id="v-veille"${r.veille ? ' checked' : ''}> Surveiller</label>
        <button type="button" class="secondaire" data-action="conseil"${enCours || !COURANTE.offres.length ? ' disabled' : ''}>Conseil de l'IA</button>
        <button type="button" class="secondaire" data-action="relancer"${enCours ? ' disabled' : ''}>Actualiser</button>
      </div></div>`;
  if (enCours) {
    zone.innerHTML = tete + `<div class="carte"><ul class="avancee">${suivi.map(s => `<li class="${esc(s.etat)}"><b>${esc(s.source)}</b><span>${esc(sourceTexte(s))}</span></li>`).join('')}</ul>
      <p class="sous">${esc(r.message || '')} Compte une demi-minute à une minute.</p></div>`;
    lierEntete();
    return;
  }
  if (!COURANTE.offres.length) {
    zone.innerHTML = tete + `<div class="vide"><p><b>Aucun vol trouvé.</b><br>${r.statut === 'erreur' ? 'Réessaie dans quelques minutes.' : 'Élargis les dates, la durée ou les destinations.'}</p></div>`;
    lierEntete();
    return;
  }
  const gs = groupes();
  const conseil = VUE.conseil ? `<div class="carte conseil">${VUE.conseil === '…' ? 'L\'IA compare les vols…' : esc(VUE.conseil)}</div>` : '';
  const nb = new Set(gs.map(g => g.v.code)).size;
  zone.innerHTML = tete + filtresHtml() + conseil +
    (gs.length ? `<p class="compte">${VUE.groupe ? pluriel(nb, 'destination') : `${pluriel(gs.length, 'vol')} vers ${pluriel(nb, 'destination')}`}, prix par personne${VUE.cabine || VUE.soute ? ' avec les bagages choisis' : ' hors bagages'}</p>` + gs.slice(0, VUE.limite).map(carte).join('')
      : '<div class="vide"><p><b>Aucun vol avec ces filtres.</b><br>Retire une compagnie, un pays exclu, une escale ou un climat.</p></div>') +
    (gs.length > VUE.limite ? `<div class="boutons" style="justify-content:center"><button type="button" class="secondaire" data-action="plus">Afficher ${Math.min(40, gs.length - VUE.limite)} de plus</button></div>` : '');
  lierEntete();
  lierFiltres();
  $$('.courbe-zone', zone).forEach(chargerCourbe);
}

function lierEntete() {
  const v = $('#v-veille');
  if (v) v.onchange = async () => {
    try {
      await api('PUT', 'recherches/' + COURANTE.recherche.id, { veille: v.checked });
      COURANTE.recherche.veille = v.checked;
      await rafraichirEtat();
      toast(!v.checked ? 'Cette recherche n\'est plus surveillée.' : ETAT && !ETAT.agent_actif ? "Recherche surveillée. L'agent est arrêté : démarre-le dans Veilles." : 'Recherche surveillée.');
    } catch (e) { toast(texteErreur(e)); v.checked = !v.checked; }
  };
}

function lierFiltres() {
  const re = () => dessinerResultats();
  $$('[data-filtre-climat]').forEach(b => { b.onclick = () => { const c = b.dataset.filtreClimat; VUE.climats.has(c) ? VUE.climats.delete(c) : VUE.climats.add(c); re(); }; });
  $$('[data-compagnie]').forEach(b => {
    b.onclick = () => {
      const c = b.dataset.compagnie;
      if (c === '+') VUE.toutesCompagnies = true;
      else if (c === '') { VUE.compagnies.clear(); VUE.sansRyanair = false; }
      else if (c === 'sans') { VUE.sansRyanair = !VUE.sansRyanair; VUE.compagnies.delete('Ryanair'); }
      else { VUE.compagnies.has(c) ? VUE.compagnies.delete(c) : VUE.compagnies.add(c); if (c === 'Ryanair') VUE.sansRyanair = false; }
      re();
    };
  });
  $('#v-pays').onchange = e => { if (e.target.value) VUE.paysExclus.add(e.target.value); re(); };
  $$('[data-remettre]').forEach(b => { b.onclick = () => { VUE.paysExclus.delete(b.dataset.remettre); re(); }; });
  $('#v-escales').onchange = e => { VUE.escales = +e.target.value; re(); };
  $('#v-cabine').onchange = e => { VUE.cabine = e.target.checked; re(); };
  $('#v-soute').onchange = e => { VUE.soute = e.target.checked; re(); };
  $('#v-heberg').onchange = e => { VUE.heberg = e.target.value; re(); };
  $('#v-voyageurs').onchange = e => { VUE.voyageurs = +e.target.value; re(); };
  $('#v-tri').onchange = e => { VUE.tri = e.target.value; re(); };
  $('#v-groupe').onchange = e => { VUE.groupe = e.target.checked; VUE.ouverts.clear(); re(); };
  $('#v-budget').onchange = e => { VUE.budgetVol = e.target.value === '' ? null : +e.target.value; re(); };
  let minuterie = null;
  $('#v-texte').oninput = e => {
    VUE.texte = e.target.value;
    clearTimeout(minuterie);
    minuterie = setTimeout(() => { re(); const t = $('#v-texte'); t.focus(); t.setSelectionRange(t.value.length, t.value.length); }, 250);
  };
}

$('#resultats').addEventListener('keydown', e => {
  if ((e.key === 'Enter' || e.key === ' ') && e.target.dataset.action === 'basculer') { e.preventDefault(); e.target.click(); }
});
$('#resultats').addEventListener('click', async e => {
  const cible = e.target.closest('[data-action]');
  if (!cible || e.target.closest('a')) return;
  const action = cible.dataset.action;
  const cle = cible.closest('.vol')?.dataset.cle;
  if (action === 'basculer') {
    VUE.ouverts.has(cle) ? VUE.ouverts.delete(cle) : VUE.ouverts.add(cle);
    dessinerResultats();
  } else if (action === 'choisir') {
    VUE.choix[cle] = cible.dataset.offre;
    dessinerResultats();
  } else if (action === 'plus') {
    VUE.limite += 40;
    dessinerResultats();
  } else if (action === 'relancer') {
    try { await api('POST', `recherches/${COURANTE.recherche.id}/relancer`); ouvrirRecherche(COURANTE.recherche.id); } catch (x) { toast(texteErreur(x)); }
  } else if (action === 'conseil') {
    demanderConseil();
  } else if (action === 'google') {
    verifierGoogle(cible.dataset.cleGoogle);
  }
});

async function demanderConseil() {
  const gs = groupes().slice(0, 15);
  if (!gs.length) return;
  const p = COURANTE.recherche.params;
  const lignes = gs.map(({ v, o }) => {
    const b = budget(o, v);
    const m = v.meteo ? `${Math.round(v.meteo.tmax)}°/${Math.round(v.meteo.tmin)}° (${v.meteo.source})` : 'météo inconnue';
    const esc_ = o.escales_aller + o.escales_retour === 0 ? 'direct' : `${o.escales_aller}+${o.escales_retour} escales`.replace('-1+-1 escales', 'escales inconnues');
    return `${v.nom} (${v.pays}) · ${dateFr(o.depart)} → ${dateFr(o.retour)}, ${o.nuits} nuits · vol ${Math.round(prixVol(o))} €/pers., ${o.compagnie_nom || 'compagnie inconnue'}, ${esc_} · ${m} · voyage complet ≈ ${Math.round(b.total)} €`;
  });
  const contexte = `Départ de ${p.origines.join(', ')}, ${VUE.voyageurs} voyageur(s), logement ${VUE.heberg}, bagages : ${[VUE.cabine && 'valise cabine', VUE.soute && 'soute'].filter(Boolean).join(' et ') || 'sac seulement'}.`;
  VUE.conseil = '…';
  dessinerResultats();
  try {
    const r = await api('POST', `recherches/${COURANTE.recherche.id}/conseil`, { lignes, contexte });
    VUE.conseil = r.texte;
  } catch (x) {
    VUE.conseil = 'Conseil indisponible : ' + texteErreur(x);
  }
  dessinerResultats();
}

async function chargerCourbe(zone) {
  try {
    const pts = await api('GET', `recherches/${COURANTE.recherche.id}/historique?ville=${encodeURIComponent(zone.dataset.ville)}`);
    if (pts.length < 2) { zone.innerHTML = '<span class="note">Pas encore assez de passages.</span>'; return; }
    const W = 300, H = 60, p = 6;
    const prix = pts.map(x => x.prix), mn = Math.min(...prix), mx = Math.max(...prix);
    const X = i => p + i * (W - 2 * p) / (pts.length - 1);
    const Y = y => mx === mn ? H / 2 : p + (mx - y) * (H - 2 * p) / (mx - mn);
    const d = pts.map((x, i) => `${i ? 'L' : 'M'}${X(i).toFixed(1)},${Y(x.prix).toFixed(1)}`).join(' ');
    zone.innerHTML = `<svg class="courbe" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none"><path d="${d}"/>${pts.map((x, i) => `<path class="point" d="M${X(i).toFixed(1)},${Y(x.prix).toFixed(1)}h.01"><title>${esc(x.quand)} : ${euros(x.prix)}</title></path>`).join('')}</svg>
      <span class="note">De ${euros(prix[0])} à ${euros(prix[prix.length - 1])} (min ${euros(mn)}, max ${euros(mx)}), ${pts.length} passages</span>`;
  } catch { zone.innerHTML = ''; }
}

// ------------------------------------------------------------------ recherches et veilles

function resume(p) {
  if (!p) return '';
  const dest = p.destinations && p.destinations.length ? p.destinations.join(', ') : 'partout';
  const retour = p.retour_du ? `, retour ${court(p.retour_du)}–${court(p.retour_au)}` : '';
  const climat = (p.climats && p.climats.length ? ' · ' + p.climats.join(', ') : '') + (p.sans_ryanair ? ' · sans Ryanair' : '') + (p.pays_exclus && p.pays_exclus.length ? ' · sauf ' + p.pays_exclus.join(', ') : '');
  return `${p.origines.join(', ')} → ${dest} · départ ${court(p.depart_du)}–${court(p.depart_au)}${retour} · ${p.nuits_min}–${p.nuits_max} nuits${climat} · ${p.voyageurs} pers.`;
}

async function chargerListe() {
  await rafraichirEtat();
  const ag = $('#agent');
  if (ETAT) {
    const actif = ETAT.agent_actif;
    ag.innerHTML = `<div><h2>${actif ? "L'agent tourne" : "L'agent est arrêté"}</h2><div class="note">${actif
      ? `${pluriel(ETAT.veilles, 'recherche')} surveillée${ETAT.veilles > 1 ? 's' : ''}.${ETAT.dernier_passage ? ' Dernier passage ' + esc(quand(ETAT.dernier_passage + ':00')) + '.' : ''}${ETAT.prochain_passage ? ' Prochain à ' + esc(ETAT.prochain_passage.slice(11).replace(':', 'h')) + '.' : ''}`
      : "Coche « Surveiller » sur une recherche, puis démarre l'agent."} ${ETAT.discord ? 'Alertes Discord actives.' : 'Discord reste à configurer dans Réglages.'}</div></div>
      <div class="boutons">
        <label class="note">Toutes les <select id="a-intervalle">${[1, 2, 3, 4, 6, 12, 24].map(h => `<option${h === ETAT.intervalle_h ? ' selected' : ''}>${h}</option>`).join('')}</select> h</label>
        <button class="principal${actif ? ' arret' : ''}" id="a-bouton">${actif ? "Arrêter l'agent" : "Démarrer l'agent"}</button>
      </div>`;
    $('#a-bouton').onclick = async () => {
      try { await api('POST', 'agent', { actif: !actif, intervalle_h: +$('#a-intervalle').value }); chargerListe(); } catch (e) { toast(texteErreur(e)); }
    };
    $('#a-intervalle').onchange = async () => {
      try { await api('POST', 'agent', { actif, intervalle_h: +$('#a-intervalle').value }); chargerListe(); } catch (e) { toast(texteErreur(e)); }
    };
  }
  let liste = [];
  try { liste = await api('GET', 'recherches'); } catch (e) { $('#liste-recherches').innerHTML = `<p class="erreur">${esc(texteErreur(e))}</p>`; return; }
  if (!liste.length) { $('#liste-recherches').innerHTML = '<div class="vide"><p><b>Aucune recherche pour l\'instant.</b><br>Lance-en une, puis coche « Surveiller ».</p></div>'; return; }
  $('#liste-recherches').innerHTML = liste.map(r => `<div class="carte ligne-r" data-id="${r.id}">
      <div><h3>${esc(r.nom)}</h3>
        <p>${esc(resume(r.params))}</p>
        <p>${r.statut === 'en_cours' ? 'Recherche en cours. ' : r.statut === 'fini' || r.statut === 'nouvelle' ? '' : `<span class="rate">${esc(r.message)}</span> `}${r.meilleur_prix != null ? `Dès <b>${euros(r.meilleur_prix)}</b> pour ${esc(r.meilleure_ville || '')}. ` : ''}${r.finie_le ? 'Mis à jour ' + esc(quand(r.finie_le)) + (r.passages > 1 ? `, ${r.passages} passages` : '') + '.' : ''}</p></div>
      <div class="boutons">
        <label class="interrupteur"><input type="checkbox" data-veille${r.veille ? ' checked' : ''}> Surveiller</label>
        <button type="button" class="secondaire" data-relancer${r.statut === 'en_cours' ? ' disabled' : ''}>Actualiser</button>
        <button type="button" class="secondaire" data-supprimer>Supprimer</button>
        <button type="button" class="principal" data-ouvrir>Voir les vols</button>
      </div></div>`).join('');
  $$('#liste-recherches .ligne-r').forEach(el => {
    const id = +el.dataset.id;
    $('[data-ouvrir]', el).onclick = () => ouvrirRecherche(id);
    $('[data-relancer]', el).onclick = async () => { try { await api('POST', `recherches/${id}/relancer`); ouvrirRecherche(id); } catch (e) { toast(texteErreur(e)); } };
    $('[data-supprimer]', el).onclick = async () => {
      if (!confirm('Supprimer cette recherche et son historique de prix ?')) return;
      try { await api('DELETE', `recherches/${id}`); if (COURANTE && COURANTE.recherche.id === id) { COURANTE = null; localStorage.removeItem('vsDerniere'); } chargerListe(); } catch (e) { toast(texteErreur(e)); }
    };
    $('[data-veille]', el).onchange = async ev => {
      try { await api('PUT', `recherches/${id}`, { veille: ev.target.checked }); chargerListe(); } catch (e) { toast(texteErreur(e)); }
    };
  });
}

// ------------------------------------------------------------------ réglages

const REGLAGES = ['aviasales_jeton', 'aviasales_marche', 'serpapi_cle', 'ia_cle', 'ia_url', 'ia_modele', 'discord_webhook', 'alerte_baisse_pct',
  'frais_cabine_lowcost', 'frais_soute_lowcost', 'frais_cabine_classique', 'frais_soute_classique'];

async function chargerReglages() {
  try {
    const r = await api('GET', 'reglages');
    REGLAGES.forEach(k => { const el = $('#r-' + k); if (el) el.value = r[k] ?? ''; });
    const { reste } = await api('GET', 'google/quota');
    $('#r-quota').textContent = reste == null ? '' : `Encore ${reste} recherches ce mois-ci.`;
  } catch (e) { $('#reglages-message').textContent = texteErreur(e); }
}
async function enregistrerReglages() {
  const corps = {};
  REGLAGES.forEach(k => { corps[k] = $('#r-' + k).value; });
  await api('PUT', 'reglages', corps);
  await chargerReglages();
  rafraichirEtat();
}
$('#form-reglages').addEventListener('submit', async e => {
  e.preventDefault();
  try { await enregistrerReglages(); $('#reglages-message').textContent = 'Enregistré.'; } catch (x) { $('#reglages-message').textContent = texteErreur(x); }
});
$('#btn-test-discord').onclick = async () => {
  try {
    await enregistrerReglages();
    await api('POST', 'discord/test');
    $('#reglages-message').textContent = 'Message de test envoyé sur Discord.';
  } catch (x) { $('#reglages-message').textContent = texteErreur(x); }
};

// ------------------------------------------------------------------ connexion

async function chargerConnexion() {
  $('#champ-serveur').hidden = !TAURI;
  $('#connexion-aide').textContent = TAURI
    ? "Adresse et jeton affichés à la fin de install.sh sur le VPS. Pour un serveur lancé sur cet ordinateur : http://127.0.0.1:8004, jeton vide."
    : 'Le jeton est affiché à la fin de install.sh sur le VPS (ligne JETON du fichier .env). Il reste enregistré dans ce navigateur.';
  if (TAURI) {
    const c = await window.__TAURI__.core.invoke('lire_config');
    $('#c-serveur').value = c.serveur || '';
    $('#c-jeton').value = c.jeton || '';
  } else {
    $('#c-jeton').value = localStorage.vsJeton || '';
  }
}
$('#form-connexion').addEventListener('submit', async e => {
  e.preventDefault();
  const msg = $('#connexion-message');
  try {
    if (TAURI) {
      await window.__TAURI__.core.invoke('ecrire_config', { config: { serveur: $('#c-serveur').value.trim(), jeton: $('#c-jeton').value.trim() } });
    } else {
      localStorage.vsJeton = $('#c-jeton').value.trim();
    }
    await api('GET', 'etat');
    msg.textContent = 'Connecté.';
    await rafraichirEtat();
    montrer('chercher');
    const der = +localStorage.vsDerniere;
    if (der) ouvrirRecherche(der);
  } catch (x) { msg.textContent = texteErreur(x); }
});

// ------------------------------------------------------------------ démarrage

(async function demarrer() {
  restaurerFormulaire();
  dessinerSources();
  if (TAURI) {
    const c = await window.__TAURI__.core.invoke('lire_config');
    if (!c.serveur) { montrer('connexion'); return; }
  }
  await rafraichirEtat();
  setInterval(rafraichirEtat, 60000);
  // Adresse directe d'une recherche : …/#r=12, ou d'une destination ouverte : …/#r=12&v=RAK
  const lien = location.hash.match(/^#r=(\d+)(?:&v=([A-Z]{3}))?/);
  const der = lien ? +lien[1] : +localStorage.vsDerniere;
  if (der) {
    await ouvrirRecherche(der);
    if (lien && lien[2] && VUE) { VUE.ouverts.add(lien[2]); dessinerResultats(); $(`.vol[data-cle="${lien[2]}"]`)?.scrollIntoView(); }
  }
})();
