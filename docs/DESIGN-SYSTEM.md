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
| `sidebar` | `#080918` | fond du dock de navigation |
| `bg` | `#0a0b1a` | nuit indigo de la fenêtre, sous l'aurore |
| `surface` / `-hover` / `-active` | `#14162b` / `#1c1f38` / `#262a48` | cartes, menus, survol, sélection ; `glass` = `surface` à 72 % (cartes posées sur l'aurore) |
| `border` / `border-strong` | blanc 8 % / 16 % | contours des cartes et des pilules |
| `text` / `text-muted` / `text-dim` | `#f4f2ff` / `#aeb0cf` / `#8386a8` | texte principal, secondaire, discret |
| `accent` | `#5b8cff` | plumage : sélection, focus, liens, progression |
| `sheen` | `#36e2ff` | reflet du plumage : second ton des dégradés, de l'aurore et des graphiques |
| `warm` | `#ff7a1f` | geste : Jouer, en jeu, vivant |
| `danger` / `success` | `#ff5a6e` / `#2fd99a` | erreur, confirmation |
| `bp-bg` | `#060716` | mode console |

Dégradés : `plumage` (120°, accent → sheen), `gesture` (120°, orange éclairci → orange →
orange assombri), `depth` (lueur d'accent en haut de page). Halos : `glow` (accent 38 %),
`warm-glow` (orange 42 %), coupés en mode Performance (`Theme.effects`).

Contrastes WCAG mesurés (sur `bg` / sur `surface`) : texte 17,7 / 16,1 ; secondaire 9,2 / 8,4 ;
discret 5,5 / 5,0 ; bleu 6,2 / 5,6 ; orange 7,5 / 6,8 ; rouge 6,5 / 5,9 ; vert 10,7 / 9,8. Texte
sur bouton bleu 6,0:1, sur bouton orange 7,3:1 ; onglet actif (texte `bg` sur pilule `text`)
17,7:1. Tout est au niveau AA, le texte courant au niveau AAA. L'aurore est trop diffuse (au plus
26 % d'opacité, en périphérie) pour faire passer un texte sous ces seuils.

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
| `radius-lg` | 18 px | panneaux, jaquette de la fiche |
| `radius-xl` | 26 px | dock, cartes de l'accueil, bandeau d'accueil, fenêtres modales, palette de commandes |
| `radius-cover` | 14 px | jaquettes |
| pilule | hauteur / 2 | boutons, puces, sélecteurs segmentés, recherche, notifications, badges |

## Mouvement

Courbes nommées (cf. easings.net) : `ease-enter` = *ease-out-quint* pour ce qui apparaît ou se
soulève ; `ease-move` = *ease-in-out-cubic* pour ce qui change de place ; `ease-pop` =
*ease-out-back* (léger rebond) pour une confirmation : interrupteur, perche de navigation,
bouton Jouer de la tuile. Durées : 120 / 220 / 380 ms (70 / 100 / 140 ms en mouvement réduit,
0 en mouvement coupé). Aucune animation linéaire hors indicateurs de chargement.

## Composants (ce qui change par rapport à Berge)

- **Fenêtre** : fond indigo traversé d'une **aurore** (nappes de lumière plumage, reflet et
  braise, en dégradés radiaux), coupée en mode Performance (`Theme.aurora`, `Theme.effects`).
- **Navigation** : un **dock flottant** de verre, détaché des bords, au lieu d'une colonne
  collée au bord. Chaque entrée est une pastille d'icône avec son libellé dessous (icône +
  texte : reconnaître plutôt que se souvenir), cible de 68 px de haut ; l'entrée active est une
  pastille pleine de plumage avec halo. Replié (fenêtre étroite, réglage *Libellés du menu*), le
  dock garde les pastilles et affiche le libellé en infobulle.
- **Barre supérieure** : flotte sur l'aurore, sans fond ni filet ; opaque seulement quand le
  contenu défile dessous.
- **Onglets** (espaces, fiche, pages) : **pilules** ; l'onglet actif est une pilule claire au
  texte sombre (contraste 17,7:1), plus de soulignement.
- **Accueil** : chaque widget de données est une **carte de verre** (loi de la région commune) ;
  les étagères de jaquettes restent posées sur la page.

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
- **Fiche** : bande en grande carte flottante (coins de 26 px, fondu interne), jaquette portant
  l'ombre du jeu, titre posé sur le fondu.
- **Mode console** : sections en pilules, boutons ronds, Jouer en pilule lumineuse.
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
