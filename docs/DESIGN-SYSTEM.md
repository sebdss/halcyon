# Système de design « Plongée » — Halcyon 2.0

> Successeur de « Berge » (1.x), conservé comme thème « Berge (1.x) » dans *Paramètres ›
> Apparence* ; sa documentation reste dans [`DESIGN-SYSTEM-BERGE.md`](DESIGN-SYSTEM-BERGE.md).
> Tout passe par `crates/halcyon-app/ui/theme.slint` ; les composants sont dans
> `components.slint` et `shell.slint`.

## Le sujet

Berge montrait le martin-pêcheur **immobile sur sa branche**. Plongée, c'est **l'instant du
plongeon** : la nuit de l'eau, l'éclat du plumage, le geste orange des pattes. Quatre principes :

1. **Profondeur.** Une encre bleutée en couches (colonne < page < surfaces). Les surfaces ont
   des coins généreux et se **soulèvent** au survol (tuiles : 4 px plus haut, ombre teintée de
   la couleur du jeu). La lumière vient des éléments actifs, jamais du décor.
2. **Deux couleurs, plus vives, chacune avec son dégradé.** Le **plumage** (`accent` → `sheen`,
   bleu martin-pêcheur vers reflet turquoise) dit *où l'on est* : sélection, focus, progression,
   onglet actif, action principale. Le **geste** (`warm`, orange des pattes) est réservé à
   **Jouer**, à l'état *en jeu* et à ce qui vit. Les dégradés ne servent qu'à ces deux rôles.
3. **La perche, devenue lumineuse.** Le trait de 3 px qui marque l'élément actif est arrondi,
   en dégradé plumage, avec un léger halo. Les rubriques s'ouvrent par une perche de 28 px
   posée sur un fil.
4. **Trois voix typographiques libres** de la fonderie Collletttivo (SIL OFL) : **Mattone**
   pour les titres, les grands chiffres et « Jouer » ; **Ronzino** pour le texte ; **Necto
   Mono** pour les compteurs et les touches (raccourcis clavier et manette).

## Couleurs

| Jeton | Valeur | Rôle |
|---|---|---|
| `sidebar` | `#07090d` | colonne de navigation (le fond de l'eau) |
| `bg` | `#0b0d13` | page |
| `surface` / `-hover` / `-active` | `#12151d` / `#191d28` / `#222736` | groupes, menus, survol, sélection |
| `border` / `border-strong` | blanc 7 % / 14 % | fils et contours |
| `text` / `text-muted` / `text-dim` | `#f4f2ec` / `#a9afbd` / `#7d8496` | texte principal (blanc papier), secondaire, discret |
| `accent` | `#3aa2ff` | plumage : sélection, focus, liens, progression |
| `sheen` | `#2ee6d6` | reflet du plumage : second ton des dégradés et des graphiques |
| `warm` | `#ff7a1f` | geste : Jouer, en jeu, vivant |
| `danger` / `success` | `#ff5a5f` / `#2fd08a` | erreur, confirmation |
| `bp-bg` | `#05070b` | mode console |

Dégradés : `plumage` (120°, accent → sheen), `gesture` (120°, orange éclairci → orange →
orange assombri), `depth` (lueur d'accent en haut de page). Halos : `glow` (accent 38 %),
`warm-glow` (orange 42 %), coupés en mode Performance (`Theme.effects`).

Contrastes WCAG mesurés (sur `bg` / sur `surface`) : texte 17,3 / 16,3 ; secondaire 8,8 / 8,3 ;
discret 5,2 / 4,9 ; bleu 7,2 / 6,8 ; orange 7,5 / 7,0 ; rouge 6,4 / 6,0 ; vert 9,7 / 9,1. Texte
sur bouton bleu 6,9:1 (11,8:1 sur le reflet), sur bouton orange 7,3:1. Tout est au niveau AA,
le texte courant au niveau AAA.

Si un thème ou l'utilisateur change l'accent sans fixer `sheen`, le reflet est dérivé de
l'accent (éclairci de 25 %) : les dégradés restent dans la même famille de couleur.

## Typographie

| Famille | Fichier | Usage |
|---|---|---|
| `Mattone` (`Theme.display`) | `Mattone-Regular.ttf` | titres de page et de section, grands chiffres, « Jouer », surtitres espacés, mode console |
| `Ronzino` (`Theme.font`) | `Ronzino-Regular/Medium/Bold.otf` | tout le texte courant (400, 500, 700) |
| `Necto Mono` (`Theme.mono`) | `NectoMono-Regular.otf` | compteurs de navigation et d'onglets, raccourcis clavier |

Mattone a la même chasse qu'Archivo Expanded Bold et Ronzino celle d'Archivo (mesuré) : les
mises en page de la 1.x tiennent sans retouche, y compris en allemand. Une seule graisse de
Mattone est embarquée : elle est déjà lourde, et une graisse plus forte élargirait les titres
de 7 %.

Échelle (× `text-scale`, 0,9 à 1,3) : 42 / 28 / 19 / 16 / 14 / 13 / 12 / 10,5 px. Les titres
d'affichage ont une approche légèrement négative (−0,3 à −0,6 px), les surtitres une approche
positive (+0,8 px).

## Forme

| Jeton | Valeur | Usage |
|---|---|---|
| `radius-sm` | 6 px | petits repères, infobulles d'index |
| `radius` | 10 px | champs, entrées de navigation |
| `radius-lg` | 14 px | panneaux, jaquette de la fiche |
| `radius-xl` | 20 px | bandeau d'accueil, fenêtres modales, palette de commandes |
| `radius-cover` | 10 px | jaquettes |
| pilule | hauteur / 2 | boutons, puces, sélecteurs segmentés, recherche, notifications, badges |

## Mouvement

Courbes nommées (cf. easings.net) : `ease-enter` = *ease-out-quint* pour ce qui apparaît ou se
soulève ; `ease-move` = *ease-in-out-cubic* pour ce qui change de place ; `ease-pop` =
*ease-out-back* (léger rebond) pour une confirmation : interrupteur, perche de navigation,
bouton Jouer de la tuile. Durées : 120 / 220 / 380 ms (70 / 100 / 140 ms en mouvement réduit,
0 en mouvement coupé). Aucune animation linéaire hors indicateurs de chargement.

## Composants (ce qui change par rapport à Berge)

- **Jouer** : pilule en dégradé *geste*, pastille sombre autour de l'icône, halo chaud, léger
  enfoncement au clic (97 %). Toujours orange, toujours le même dessin.
- **Bouton principal** : pilule en dégradé *plumage*, halo bleu au survol et au focus.
- **Bouton secondaire, puces, sélecteur segmenté, recherche** : pilules sur `surface`.
- **Tuile de jeu** : jaquette aux coins de 10 px, ombre teintée de la couleur du jeu, soulèvement
  de 4 px, bouton Jouer rond qui remonte avec un rebond.
- **Navigation** : entrée active en pilule baignée de plumage, perche lumineuse ; lueur du
  plumage en haut de la colonne.
- **Accueil** : le jeu à reprendre occupe toute la largeur (affiche qui se fond dans la page),
  surtitre en pilule, titre en Mattone 42 px.
- **Fiche** : bande plus haute qui s'enfonce dans la page, jaquette portant l'ombre du jeu,
  titre posé sur le fondu.
- **Interrupteur et curseur** : pistes arrondies en plumage, curseurs ronds blancs.
- **Notification** : pilule avec pastille d'état.
- **État vide** : médaillon (icône dans un cercle de plumage diffus).

## Icônes

**Phosphor** (MIT), graisse *bold* (*fill* pour Jouer et le favori actif), toutes sur la même
grille de 256 unités ; teintées par `colorize` comme avant. Les noms de `Icons` n'ont pas
changé.

## Règles conservées

- Racines de composants « nues » (aucune animation, opacité, ombre ou visibilité conditionnelle
  sur la racine) : le compilateur Slint ne recopie pas le composant.
- Aucune valeur visuelle en dur : tout vient de `Theme`.
- Focus toujours visible (anneau de 2 px), jamais seul indicateur d'état.
- Mode Performance : halos et ombres larges coupés.
