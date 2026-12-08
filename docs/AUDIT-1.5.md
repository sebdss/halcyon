# Halcyon V1.5 — Audit et plan d'évolution

> Phase 1 du cahier des charges « Halcyon V1.5 — The Ultimate Gaming Ecosystem ».
> Base auditée : `main` @ `3149521` (version **1.0.2**, 3 décembre 2026).

## 1. État du dépôt

| Élément | Constat |
|---|---|
| Taille | ~54 700 lignes Rust, ~16 000 lignes Slint, 7 crates |
| Crates | `core` (pur, testé), `storage` (SQLite v7, settings, secrets, logs), `integrations` (plateformes, sysmon, mods, frametimes…), `audio`, `installer`, `update` (HUS), `app` (UI + 40 contrôleurs) |
| UI | Slint 1.18, femtovg + repli logiciel, design system « Berge », 22 pages, rendu 3D OpenGL (`gl3d`) pour l'étagère/musée |
| Navigation | 6 espaces : Accueil · Bibliothèque · Minecraft · Activité (Que jouer, Succès, Stats, Récap, Journal) · Outils (Téléchargements, Mises à jour, Stockage, Sauvegardes, Émulateurs) · Système (Performances, Apparence, Paramètres) |
| Stockage | SQLite WAL, migrations `PRAGMA user_version` v1→v7, `settings.json` atomique, coffre de secrets (DPAPI / 0600) |
| Mises à jour | HUS : GitHub Releases, Stable/Beta, Ed25519 + SHA-256, ZIP Windows / AppImage Linux, retour arrière |
| CI | `build.yml` : tests + clippy + build release sur `windows-latest` et `ubuntu-22.04` ; `release.yml` signé sur tag |
| Retirés en 1.0.0 (décision de Sebi) | Jeu à distance, **extensions**, page Manettes |

## 2. Cahier des charges V1.5 face à l'existant

Une grande partie de la V1.5 existe déjà. Le travail porte surtout sur les **manques** et sur l'**unification** (sessions, hub), pas sur une réécriture.

### Module A — Gaming Library : ✅ ~90 % fait
Existant : Steam, Epic (ancien + nouveau launcher 1.0.2, Heroic/Legendary), GOG, 7 autres launchers, standalone, émulateurs/ROM, ajout manuel, collections (+ intelligentes), favoris, recherche floue, filtres avancés, fiche cinématographique, temps de jeu, dernière session, statut d'installation, historique de versions, désinstallation.
**Manques** : fiche « Résumé » réunissant sessions + perfs + mods (dépend de E/D/C) ; peu de chose d'autre.

### Module B — Gaming Statistics : ✅ ~70 %
Existant : `core::stats` (semaines/mois, série), page Statistiques, Récap semaine/mois/année avec comparaison à la période précédente, story PNG/MP4, journal d'activité.
**Manques** : activité quotidienne (heatmap), comparaison libre entre deux périodes, statistiques annuelles détaillées, historique des performances dans les stats, graphiques interactifs (survol / valeur exacte).

### Module C — Mod Manager : ⚠️ ~55 %
Existant : `integrations::mods` (adaptateurs générique, BepInEx, paks Unreal), import ZIP/dossier, profils, plan avec **conflits**, déploiement réversible (originaux copiés, fichiers modifiés jamais supprimés), version Nexus. Minecraft a son propre gestionnaire (0.5).
**Manques** : dépendances entre mods, historique des modifications, export/import de profils, autres archives (7z), adaptateurs **déclaratifs** (JSON, comme les émulateurs) pour ajouter des jeux sans code, page Mods globale (aujourd'hui : onglet de la fiche).

### Module D — Performance Center : ⚠️ ~45 %
Existant : `sysmon` (CPU global/cœurs, RAM/swap, GPU usage + VRAM via PDH/D3DKMT, sysfs, NVML), disques (espace), processus groupés, coût propre de Halcyon, historique glissant, recommandations, résumé par partie (`perf_sessions`), FPS / 1 % low / 0,1 % low / frametimes **par lecture des journaux MangoHud et PresentMon**.
**Manques** : températures CPU/GPU, débit réseau, E/S disque, consommation, ventilateurs, alertes configurables, rapports exportables, ingestion automatique du journal MangoHud en fin de session, comparaison entre sessions.

### Module E — Gaming Sessions : ⚠️ ~40 %
Existant : détection lancement/fermeture, chronométrage (`play_sessions`), résumé perf (`perf_sessions`), notes **par jeu**.
**Manques** : `play_sessions` et `perf_sessions` ne sont pas liées (jointure approximative par date) ; pas de notes **par session** ; pas de page Sessions ni de bilan de session.

### Module F — Gaming Hub : ⚠️ ~60 %
La coquille à espaces fait déjà office de hub. **Manques** : réorganisation vers la navigation demandée (Sessions, Mods, Performances au premier niveau), accueil personnalisable déjà en widgets → ajouter « Reprendre », « Résumé perf ».

## 3. Décisions (validées le 8 décembre 2026)

1. **Extensions** : non réintroduites. L'extensibilité passe par des **définitions JSON**
   (émulateurs, plateformes et, en 1.5, adaptateurs de mods) : aucune exécution de code tiers.
2. **Overlay** : aucune injection (anti-triche EAC/BattlEye/Vanguard, stabilité). Overlay =
   **MangoHud** (Linux, intégré à Bazzite ; activé par jeu dans le profil de lancement, journaux
   relus par Halcyon) et **fenêtre compagnon** + RTSS/PresentMon sous Windows.
3. **Méthode** : une seule branche `v1.5`, une demande de fusion à la fin.
4. **Numérotation** : 1.0.2 → `1.5.0`, publiée directement sur le canal Stable (choix de Sebi, sans préversion Beta).

## 4. Faisabilité technique des capteurs

| Mesure | Linux (Bazzite, KDE/GNOME) | Windows 10/11 |
|---|---|---|
| Temp. CPU | ✅ hwmon (`coretemp`, `k10temp`) via `sysinfo::Components` | ⚠️ pas d'API fiable sans pilote noyau. WMI `MSAcpi_ThermalZone` souvent absent/faux. **Pas** de WinRing0 (pilote vulnérable, bloqué par Defender). → « non disponible », ou lecture de LibreHardwareMonitor s'il tourne déjà (WMI) |
| Temp. / conso / ventilo GPU NVIDIA | ✅ NVML (déjà chargée dynamiquement) | ✅ NVML |
| Temp. / conso / ventilo GPU AMD | ✅ sysfs hwmon `amdgpu` | ⚠️ ADLX (SDK AMD) — reporté |
| Ventilateurs carte mère | ✅ hwmon si exposés | ❌ sans pilote |
| Réseau | ✅ `sysinfo::Networks` | ✅ `sysinfo::Networks` |
| E/S disque | ✅ `/proc/diskstats` | ✅ PDH `PhysicalDisk` |
| Conso CPU | ⚠️ RAPL (`/sys/class/powercap`, souvent root seulement) | ❌ |
| FPS / frametimes | ✅ journaux MangoHud (Steam/Proton/natif) | ⚠️ PresentMon (ETW : admin ou groupe « Performance Log Users ») |

Règle : toute valeur indisponible est affichée « non disponible » avec la raison, jamais estimée.

## 5. Plan par phases (dépendances)

```
Phase 2 (fondations) ──► Phase 3 (Stats + Sessions) ──► Phase 6 (Library + Hub)
        │                        ▲                              │
        ├──► Phase 4 (Perf) ─────┘                              ▼
        └──► Phase 5 (Mods) ───────────────────────────► Phase 7 (UI) ► 8 (optim) ► 9 (tests, 1.5.0)
```

| Phase | Contenu | Livrable |
|---|---|---|
| 2 — Fondations | Migration **v8** (additive, base lisible par 1.0.x) : `play_sessions.notes`, `play_sessions.perf_id`, `perf_sessions` + colonnes temp/réseau/fps, `mod_history`, `perf_alerts`. Module `core::session` (bilan pur, testé). Trait `SensorSource` par OS dans `integrations::sensors` (Linux hwmon/NVML/sysfs, Windows NVML/PDH). Réglages : monitoring global on/off, intervalles, mode économie. | 1.5.0 interne |
| 3 — Stats + Sessions | Page **Sessions** (historique, filtre par jeu, bilan : durée, jeu, perfs, notes). Liaison session ↔ perf. Stats : heatmap quotidienne, comparaison de deux périodes, vue annuelle, survol des graphiques. | beta.1 |
| 4 — Performance Center | Capteurs du § 4, alertes (seuils + hystérésis, notification sans vol de focus), ingestion auto MangoHud à la fin d'une partie (chemin `MANGOHUD_CONFIG=output_folder`), comparaison de sessions, rapport exportable (Markdown/CSV). | beta.2 |
| 5 — Mod Manager | Adaptateurs déclaratifs JSON, dépendances (graphe + ordre, détection de manquants/cycles), historique, export/import de profils (`.halcyonmods` = JSON, sans fichiers de mods), 7z, page Mods globale. Confirmation avant toute suppression. | beta.3 |
| 6 — Library + Hub | Onglet « Résumé » de la fiche, nouvelle navigation : Accueil · Bibliothèque · Sessions · Statistiques · Mods · Performances · Téléchargements · Paramètres (Minecraft conservé). Widgets d'accueil « Reprendre » et « Résumé perf ». | beta.4 |
| 7 — UI | Harmonisation « Berge » des nouvelles pages, manette sur les nouvelles pages, responsive (≥ 1024 px). | beta.5 |
| 8 — Optimisation | Mesures `tools/bench.py` vs 1.0.2 (RAM repos ≤ +5 Mo, démarrage, CPU 0 % au repos), fils de mesure arrêtés hors page/partie. | — |
| 9 — Release | Tests Windows + Bazzite, notes de version, guide, `1.5.0` Stable. | 1.5.0 |

Après chaque phase : `cargo test --workspace`, clippy, build release, contrôle visuel, mise à jour de la doc.

## 6. Contraintes conservées

- Aucun runtime async ; un fil par tâche, arrêté par drapeau + `unpark`.
- Racines de composants Slint « nues » (coût du code généré, cf. 0.4.0).
- Migrations additives uniquement ; aucune donnée réécrite au premier lancement.
- Aucune donnée fictive : champ vide ou « non disponible ».
- Pas de chemins Windows en dur dans le code commun (`#[cfg]` + modules par OS).

## 7. Avancement

| Phase | État | Détail |
|---|---|---|
| 1 — Audit | ✅ | ce document |
| 2 — Fondations | ✅ | schéma **v8** ; `storage::sessions` (sessions détaillées, notes, lien session ↔ performances dans les deux ordres d'écriture, historique des mods) ; `core::session` (totaux de période, comparaison, bilan par rapport aux parties précédentes) ; `stats::daily` ; `integrations::sensors` (hwmon, NVML, réseau) ; `Settings::monitoring` (interrupteur général, intervalles, mode économie) appliqué aux fils de mesure ; capteurs enregistrés dans le résumé de chaque partie |

| 3 — Stats + Sessions | ✅ | page **Sessions** (`ctl_sessions.rs`, `sessions_state.slint`, `pages/sessions.slint`) ; statistiques : carte de chaleur (`stats::heat_grid`), comparaison glissante (`session::PeriodTotals`), par année (`stats::yearly`), survol des barres ; textes traduits dans les six langues ; vérifié à l'écran (Xvfb, bibliothèque de démonstration) |

| 4 — Performance Center | ✅ | `integrations::alerts` (seuils, deux relevés, réarmement), capteurs en direct et activité des disques (`sensors`), lecture automatique du journal d'images en fin de partie (`frametimes::{log_since, mangohud_log_dir}`), réglages et rapport dans la page ; vérifié de bout en bout (jeu factice écrivant un journal MangoHud : session reliée, FPS enregistrés) |

| 5 — Mod Manager | ⏭️ sautée | décision de Sebi (8 décembre 2026) ; le gestionnaire de mods 1.0 (onglet Mods de la fiche) reste tel quel. La table `mod_history` (v8) est créée mais pas encore alimentée. |
| 6 — Library + Hub | ✅ | navigation du cahier des charges (7 espaces, `Spaces.tabbed`), Minecraft dans la Bibliothèque, widgets *Dernière session* et *Performances récentes*, lien fiche → sessions du jeu |

| 7 — Interface | ✅ | Sessions au clavier et à la manette (`SessionsUi.step`, routé par le gestionnaire de touches global), vérification à 1024 × 700 (Sessions, Statistiques, Performances), libellés du bilan sur deux lignes |
| 8 — Optimisation | ✅ | 1.0.2 contre 1.5.0 sur la même machine : +2,5 Mo à l'accueil (objectif ≤ +5 Mo), 0,1 % de processeur au repos dans les deux cas, démarrage inchangé ; aucun fil permanent ajouté (`docs/PERFORMANCES.md`, `bench-1.5.0.json`) |
| 9 — Préparation | ✅ | version `1.5.0` (canal Stable, choix de Sebi), notes `NOTES-1.5.0.md`, section du CHANGELOG reprise par `release.yml`, tests (hors interface en local, interface par la CI), demande de fusion `v1.5` → `main` |

**À valider sur une vraie machine après publication** : capteurs NVIDIA (NVML) et hwmon
sur Bazzite, lecture d'un vrai journal MangoHud, alertes (notification pendant un jeu en plein
écran), installateur Windows et AppImage de la préversion.

Limite de l'environnement de développement : la compilation des **tests** de `halcyon-app`
dépasse la mémoire disponible (7 Go) ; ce crate est vérifié par `cargo check` et `cargo clippy` localement (le binaire se construit
avec 8 Go d'échange), et ses tests passent par la CI (Windows et Linux) à chaque envoi.
