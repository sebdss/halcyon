# Halcyon 1.5.0-beta.1 — l'écosystème gaming

La 1.5 fait de Halcyon le centre de contrôle de vos parties : chaque session a son bilan,
les statistiques s'enrichissent, le Performance Center lit enfin les capteurs du PC et les
FPS de vos jeux, et la navigation est réorganisée autour de ces usages. Tout reste local :
aucun compte, aucune donnée envoyée.

Préversion publiée sur le canal **Beta**. Plan et décisions : [`AUDIT-1.5.md`](AUDIT-1.5.md) ·
guide : [`GUIDE.md`](GUIDE.md) · détail : [`CHANGELOG.md`](../CHANGELOG.md).

## Ce qui change pour vous

### Une nouvelle navigation
Le menu suit maintenant ce que vous faites : **Accueil**, **Bibliothèque**, **Sessions**,
**Statistiques**, **Performances**, **Téléchargements**, **Paramètres**.
- **Minecraft Java Edition** est rangé dans la Bibliothèque (colonne de gauche, *Espaces*),
  ou `Ctrl+8`. Son badge « en jeu » s'affiche sur *Bibliothèque*.
- *Sessions* regroupe l'historique, le Journal et *Que jouer ?* ; *Statistiques* la vue
  d'ensemble, le Récap et les Succès ; *Téléchargements* les mises à jour, le stockage, les
  sauvegardes et les émulateurs ; *Paramètres* l'Apparence.
- `Ctrl+1` … `Ctrl+7` ouvrent les entrées du menu dans l'ordre.

### Sessions : le bilan de chaque partie
- Liste de vos parties sur 7 jours, 30 jours, 12 mois ou depuis le début, filtrable par jeu
  et parcourable aux flèches ou à la manette.
- Pour chaque partie : durée et mesures (FPS, 1 % et 0,1 % low, charge et température du
  processeur et de la carte graphique, mémoire, puissance, réseau), chacune comparée à vos
  parties précédentes du même jeu (« −7 % que d'habitude »).
- **Notes** propres à chaque session.
- À la fin d'une partie, la notification du centre de commandes ouvre son bilan.

### Statistiques
- **Activité quotidienne** sur 26 semaines (le détail d'un jour au survol).
- **Comparer** : 7 jours, 30 jours ou 12 mois glissants face à la période précédente.
- Temps de jeu **par année** ; valeur des barres au survol.

### Performance Center
- **Capteurs** : températures, puissance et ventilation des cartes graphiques (NVIDIA par
  NVML, AMD par le pilote), température du processeur et ventilateurs sous Linux, débit
  réseau, activité des disques.
- **FPS automatiques** : le journal MangoHud (Linux) ou PresentMon (Windows) écrit pendant
  une partie est lu à sa fin. Sur Bazzite, ajoutez `output_folder=…` et `autostart_log=1` à
  `~/.config/MangoHud/MangoHud.conf` : chaque partie lancée avec MangoHud est mesurée.
- **Alertes** pendant les parties (processeur, carte graphique, mémoire), à seuils
  réglables : une notification qui ne fait pas quitter le jeu, sans répétition.
- **Réglages de la surveillance** : interrupteur général (plus aucune mesure), capteurs,
  mode économie de ressources, fréquences.
- **Rapport** exportable (Markdown).

### Accueil et fiche
- Widget **Dernière session** (activé d'office) et **Performances récentes** (à activer dans
  *Personnaliser l'accueil*).
- Dans la fiche d'un jeu, *Sessions suivies* mène aux bilans de ses parties.

## Ce que Halcyon ne fait pas (volontairement)
- **Aucune injection dans les jeux** : pas d'overlay maison (anti-triche, stabilité). Les FPS
  viennent de MangoHud ou PresentMon.
- **Température du processeur sous Windows** : affichée « non disponible ». Elle exige un
  pilote noyau (WinRing0 et équivalents, vulnérables et bloqués par Microsoft Defender), que
  Halcyon n'installe pas.
- Une mesure que la machine ne fournit pas n'est jamais estimée.

## Données
Base de données **v8** : colonnes et une table ajoutées, rien n'est réécrit. Une base v8 reste
lisible par la 1.0.x : revenir en arrière ne perd rien (les notes de session et les nouvelles
mesures sont simplement ignorées). Réglages : la section `monitoring` de `settings.json` est
créée avec ses valeurs par défaut.

## Pas dans cette version
Le gestionnaire de mods du cahier des charges 1.5 (adaptateurs déclaratifs, dépendances,
profils partageables) a été reporté ; celui de la 1.0 (onglet *Mods* de la fiche) est inchangé.
