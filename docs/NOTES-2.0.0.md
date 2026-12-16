# Halcyon 2.0.0 — Plongée

Halcyon change de visage. Après « Berge », l'identité de la 1.x, voici **« Plongée »** : l'instant
où le martin-pêcheur plonge. Plus profonde, plus lumineuse, plus vivante, sans rien retirer de
ce que Halcyon sait faire. Vos données ne changent pas : la base reste la même et revenir à la
1.5 ne perd rien.

Version publiée directement sur le canal **Stable**. Détail : [`CHANGELOG.md`](../CHANGELOG.md) ·
design system : [`DESIGN-SYSTEM.md`](DESIGN-SYSTEM.md).

## Ce qui change pour vous

### Une nouvelle identité
- **Une autre fenêtre** : le fond est une nuit indigo traversée d'une aurore de lumière ; la
  navigation devient un **dock flottant** (chaque entrée : une pastille d'icône et son libellé),
  la barre du haut flotte, les onglets sont des **pilules** et les widgets de l'accueil des
  **cartes de verre**.
- **Palette** : nuit indigo, bleu du martin-pêcheur plus électrique avec son reflet cyan,
  orange des pattes plus chaud. Tous les
  textes atteignent au moins le niveau AA de contraste, et le niveau AAA pour le texte courant.
- **Polices** libres de la fonderie italienne Collletttivo : **Mattone** pour les titres et les
  chiffres, **Ronzino** pour le texte, **Necto Mono** pour les compteurs et les raccourcis.
- **Icônes** Phosphor, dessinées sur une même grille.
- Vous préférez l'ancienne apparence ? Thème **« Berge (1.x) »** dans *Paramètres › Apparence*.

### Des pages plus vivantes
- **Accueil** : le jeu à reprendre s'affiche en pleine largeur, comme une affiche qui se fond
  dans la page, avec son surtitre et son titre en grand.
- **Fiche d'un jeu** : la bande illustrée devient une grande carte flottante, plus haute, sur
  laquelle se pose le titre ; la jaquette porte l'ombre de la couleur du jeu.
- **Bibliothèque et étagères** : au survol, la jaquette se soulève avec une ombre teintée et le
  bouton Jouer remonte avec un petit rebond.
- **Jouer** : une pilule orange en dégradé, avec un halo chaud et un léger enfoncement au clic.
  Boutons, filtres, recherche et sélecteurs passent en pilules ; interrupteurs et curseurs
  sont ronds.
- **Mode console** : sections en pilules, boutons ronds, Jouer en pilule lumineuse, cartes
  adoucies, halo autour de l'élément sélectionné.
- **Sessions** : quand aucune partie n'est encore suivie, la page le dit clairement au centre.

### Mouvement
Chaque animation a maintenant sa courbe : une sortie franche pour ce qui apparaît, un
déplacement symétrique pour ce qui change de place, un petit rebond pour une confirmation. Les
réglages *Mouvement réduit* et *Aucun mouvement* sont respectés, et le mode Performance coupe
les halos.

## Corrigé
- **Fortnite comptait double** dans les Statistiques et sur l'accueil quand la bibliothèque
  contenait plusieurs entrées Fortnite (launcher Epic, Heroic, ajout manuel). Le temps du compte
  n'est plus compté qu'une fois ; chaque fiche Fortnite garde ce temps.
