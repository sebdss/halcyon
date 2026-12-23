# Audit de l'interface 2.0 « Plongée » (23 décembre 2026)

> Base : branche `v2.0` @ `233d9cf` (PR #22, non publiée). Application lancée avec une
> bibliothèque de 49 jeux, fenêtre de 1440 × 900 puis de 800 × 560 à 1600 × 1000.

## Constats

| Gravité | Constat | Traitement |
|---|---|---|
| Fond | L'identité ne dit rien de Halcyon : indigo, halos, verre et pilules sont le style par défaut de beaucoup d'applications récentes | Nouvelle direction « Irisation » |
| Fond | Structure inchangée depuis la 1.x (colonne à gauche, barre de recherche, carte bannière) : la différence se voit peu | Navigation en haut, scène, bande |
| Haute | Bibliothèque : le dock et la colonne de filtres prennent 360 px sur 1440 ; 10 jaquettes visibles | Pleine largeur : 14 jaquettes |
| Haute | Texte posé sur les bannières : lisibilité dépendante de l'image, voiles qui la salissent | Texte sur aplat, image entière |
| Haute | Échap ne ferme pas *Ajouter un jeu* ni *Collections intelligentes* depuis un champ | Corrigé |
| Moyenne | Couleur d'un jeu tirée de son nom, sans rapport avec sa jaquette | Dominante de la jaquette |
| Moyenne | Fenêtre étroite : plateformes personnalisées absentes des filtres | Corrigé |
| Moyenne | Performances : deux rangées de trois mesures aux colonnes décalées | Blocs égaux |
| Moyenne | Titres et texte de tailles proches : peu de hiérarchie d'une page à l'autre | Échelle d'affichage séparée |
| Basse | « 0 session · Jamais joué » en titre d'une page vide | « Aucune session » |
| Basse | Accents « Martin-pêcheur » et « Bleu » identiques | Corrigé |
| Basse | Imports Rust inutilisés après le découpage | Retirés |

## Vérifications

- `cargo clippy -D warnings` et 47 tests de `halcyon-app` réussis (interface en aperçu dynamique).
- Contrastes calculés sur 360 teintes : `docs/DESIGN-SYSTEM.md`.
- Captures sous Linux (Xvfb) de toutes les pages du menu, des cinq vues de la bibliothèque et du
  mode console (rangée, étagère, musée, bibliothèque, centre de contrôle).

## Non vérifié

- Rendu sous Windows et sur une vraie carte graphique.
- Vraies bannières et jaquettes : les essais utilisent des visuels générés.
- Navigation complète à la manette.
- Site vitrine et vidéo : ils montrent encore l'interface de la 1.x.
