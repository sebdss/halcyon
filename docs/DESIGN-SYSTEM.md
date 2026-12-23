# Système de design « Irisation » — Halcyon 2.0

> Successeur de « Berge » (1.x), conservé comme thème « Berge (1.x) » dans *Paramètres ›
> Apparence* ; sa documentation reste dans [`DESIGN-SYSTEM-BERGE.md`](DESIGN-SYSTEM-BERGE.md).
> Tout passe par `crates/halcyon-app/ui/theme.slint` ; les composants sont dans
> `components.slint`, `shell.slint` et `stage.slint`.

## L'idée

Le bleu du martin-pêcheur n'est pas un pigment. C'est une couleur de structure, qui change selon
ce que l'on regarde. L'interface fait pareil : **elle prend la couleur du jeu affiché**. Un jeu
vert donne une fenêtre verte, le suivant une fenêtre prune. Halcyon s'efface derrière les jeux et
reste reconnaissable à sa forme : aplats nets, titres immenses et étroits, bouton Jouer orange.

1. **Une teinte à la fois.** Toute la palette dérive de `Theme.tint`.
2. **Des aplats.** Ni dégradé, ni halo, ni verre. Un plan se distingue du voisin par sa clarté.
3. **Le texte n'est jamais posé sur une image.** Sa lisibilité ne dépend pas de la bannière.
4. **Une seule couleur fixe**, l'orange des pattes : Jouer, et ce qui est en cours.

## Couleur

La teinte est la dominante de la jaquette (`images::dominant_colors` : tranche de teinte la plus
présente, pondérée par sa vivacité), calculée au décodage. Sans jaquette, elle vient du nom du
jeu ; une jaquette grise donne une interface neutre. La fenêtre la fait glisser d'un jeu à
l'autre en 420 ms (`live-tint`, `app.slint`), sans animation en mouvement réduit ou en mode
Performance.

Qui donne la teinte : le jeu à l'affiche sur l'accueil, le jeu ouvert sur sa fiche, le jeu
sélectionné en carrousel, en immersif et en mode console. Les autres pages gardent la dernière.

Les rôles sont définis en **OKLCH** : clarté fixe, chroma proportionnel à celui de la teinte
(`k`, plafonné à 1).

| Jeton | Clarté | Chroma max. | Rôle |
|---|---|---|---|
| `sidebar` | 0,165 | 0,038 | barre de navigation, bande, champs de saisie |
| `bg` | 0,215 | 0,050 | page |
| `surface` / `-hover` / `-active` | 0,265 / 0,315 / 0,362 | 0,058 à 0,076 | blocs, boutons, survol |
| `field` | 0,440 | 0,135 | grand aplat : scène, chiffre à l'affiche |
| `accent` / `on-accent` | 0,875 / 0,200 | 0,105 / 0,050 | bloc actif, liens, progression |
| `text` / `-muted` / `-dim` | 0,975 / 0,835 / 0,760 | 0,008 à 0,042 | texte |
| `warm` | `#ff7a1f` | fixe | Jouer, en jeu, action à faire |
| `danger` / `success` | `#ff8a86` / `#5fdca4` | fixes | erreur, confirmation |

Contrastes WCAG, **valeur la plus basse sur les 360 teintes** et tous les chromas :

| | `bg` | `surface` | `surface-hover` | `surface-active` |
|---|---|---|---|---|
| `text` | 15,9 | 13,8 | 11,5 | 9,5 |
| `text-muted` | 10,4 | 9,0 | 7,5 | 6,2 |
| `text-dim` | 8,1 | 7,0 | 5,8 | 4,8 |
| `accent` | 11,0 | 9,7 | 8,2 | 6,9 |
| `warm` | 6,6 | 5,7 | 4,7 | 3,9 |
| `danger` | 7,5 | 6,5 | 5,4 | 4,5 |
| `success` | 10,0 | 8,6 | 7,2 | 5,9 |

Sur `field` : blanc 6,7, `on-field-muted` 4,9. `on-accent` sur `accent` : 11,3.
Contour des champs (`border-strong`) sur `sidebar` : 3,3 (seuil 3).

L'orange n'est pas employé comme couleur de texte sur `field` (2,6:1) ; le bouton Jouer y porte
un texte sombre à 7,3:1.

**Thèmes à couleurs fixes** (`adaptive` faux) : les couleurs `base-*` remplacent la palette
dérivée. Les fichiers de thème de la 1.x restent valides ; `sheen` est accepté et ignoré. Un
accent choisi par l'utilisateur l'emporte sur l'accent dérivé ; *Automatique* le rend au jeu.

## Typographie

**Sofia Sans** (Lettersoup, SIL OFL), en deux largeurs :

| Famille | Usage |
|---|---|
| Sofia Sans Extra Condensed 800 (`Theme.display`) | titres, navigation, onglets, grands chiffres, Jouer |
| Sofia Sans 400, 500, 700 (`Theme.font`) | texte |

Tailles d'affichage `d-*` : 104 / 64 / 44 / 30 / 24 / 19 px. Tailles de texte `t-*` : 20 / 17 /
15 / 14 / 13 / 12 px. Toutes suivent `text-scale` (0,9 à 1,3). Les deux jeux ne s'échangent pas :
à taille égale, la police étroite paraît un tiers plus petite.

Les fichiers réunissent les sous-ensembles latin et latin étendu de Fontsource. Les métriques
verticales de la police étroite sont resserrées (0,80 / 0,17) pour que deux lignes de titre
forment un bloc.

## Forme et espace

Coins de 4 / 6 / 8 / 10 px, jaquettes 5 px. Blocs voisins séparés par 12 px. Marge de page 36 px
(24 en densité compacte). Barre de navigation 60 px, onglets d'espace 84 px.

## Composition

- **Barre de navigation** (`TopBar`), en haut, sur toute la largeur : sept espaces écrits en
  grand, l'espace ouvert en bloc plein. Icônes seules sous 1400 px, au réglage *Libellés du menu*
  et en mode minimaliste. Sous 960 px, les boutons d'affichage se retirent : ceux de la fenêtre
  ne sont jamais poussés dehors.
- **Onglets d'espace** (`SpaceBar`) : ils tiennent lieu de titre de page.
- **Scène** (`Stage`) : aplat de la couleur du jeu à gauche (titre, repères, actions),
  illustration entière à droite. Titre dimensionné pour tenir en deux lignes. Empilée sous
  900 px. Partagée par l'accueil, la fiche, la vue immersive et le mode console.
- **Bande** de l'accueil : un clic ou le focus met le jeu à l'affiche, un second clic ouvre sa
  fiche ; Espace le lance.
- **Bibliothèque** : jaquettes sur toute la largeur ; sources en grands mots ; une rangée de
  filtres, la même dans toutes les vues.
- **Rubrique** (`Rubric`) : un bloc plein avec son titre. `RubricHead` : titre seul, au-dessus
  d'une liste.

## Règles d'usage (UX)

- Reconnaître plutôt que se souvenir : la navigation est en toutes lettres.
- Fitts : les actions principales font 64 px de haut, les boutons de la barre touchent le bord.
- Hick : une seule action orange par écran.
- Un état n'est jamais porté par la seule couleur : bloc plein, trait épais, coche ou texte.
- Focus toujours visible : cadre clair de 3 px.
- Échap ferme toute fenêtre modale, même depuis un champ de saisie.

## Mouvement

`ease-enter` (*ease-out-quint*), `ease-move`, `ease-pop` ; 110 / 200 / 360 ms. Les animations
répondent à un geste ; aucune entrée de page décorative au-delà d'un fondu court. *Mouvement
réduit*, *Aucun mouvement* et le mode Performance sont respectés.

## Règles conservées

- Racines de composants « nues » (aucune animation, opacité ou visibilité conditionnelle sur la
  racine) : le compilateur Slint ne recopie pas le composant.
- Aucune valeur visuelle en dur : tout vient de `Theme`.
- Icônes Phosphor (MIT).

## Travailler sur l'interface sans recompiler

    SLINT_LIVE_PREVIEW=1 cargo build -p halcyon-app --features slint/live-preview

L'interface est alors lue depuis les fichiers `.slint` et se recharge à chaque enregistrement.
Le même drapeau permet de lancer les tests de `halcyon-app` sur une machine de 8 Go, là où la
génération complète de l'interface n'y tient pas.
