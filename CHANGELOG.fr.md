# Nouveautés

Version française de `CHANGELOG.md` : mêmes sections, même ordre.

## 0.6.5

- Audits récents : les pages aux adresses proches (`/a/b` et `/a-b`) gardent chacune leur copie enregistrée. Avant, la dernière remplaçait l'autre.
- Audits récents : l'écran d'accueil indique la place occupée par les audits enregistrés et peut tous les afficher. Les audits sortis de la liste sont de retour.
- Fichier ▸ Audits enregistrés : effacez automatiquement les audits après 30 jours, 90 jours ou un an, ou au-delà d'une taille maximale. Au-delà de 1 Go, les plus anciens sont effacés, sauf si vous changez ce réglage.
- Un score modifié par une mise à jour de l'application est marqué Obsolète jusqu'à ce que vous ouvriez ou relanciez l'audit.
- Un enregistrement interrompu ne fait plus perdre vos réglages ni un audit enregistré.

## 0.6.4

- Comparer avec Lighthouse : un nouveau bouton lance Lighthouse de Google sur cet ordinateur et affiche ses scores et contrôles à côté de ceux de 3CS. Il faut Node.js et Google Chrome.
- Le guide de notation indique maintenant quel contrôle 3CS correspond à quel audit Lighthouse, et ce que seul l'un des deux vérifie.
- Les anciennes pages à cadres (framesets) sont maintenant lues à travers leurs cadres. Elles n'affichaient ni mots, ni liens, ni images.
- macOS : un temps de réponse du serveur inconnu de WebKit est indiqué n/d au lieu de 0 ms.
- Windows : l'application se compile de nouveau. La version 0.6.3 est sortie sans téléchargement pour Windows.
- Windows : les anciennes pages qui ne sont pas en UTF-8 gardent leurs lettres accentuées ; les mots sont donc comptés et comparés correctement.

## 0.6.3

- Les cinq cartes de score de la vue d'ensemble ouvrent la section du rapport qui les explique.
- Performance sur macOS : la page est chargée trois fois et la médiane du temps de chargement et des Web Vitals est conservée, pour qu'un chargement lent ou chanceux ne fixe plus le score.
- Windows : le moteur rapide télécharge maintenant les fichiers référencés par la page ; le poids transféré et le temps de chargement sont donc mesurés et comptent dans le score. Les temps d'affichage, le contraste et la taille des cibles tactiles nécessitent toujours une page rendue et restent hors score.
- Liste « Bloquant le rendu » : scripts et feuilles de style sont triés par taille, du plus gros au plus petit. Les tailles que le navigateur masque pour les fichiers tiers restent vides au lieu d'afficher 0.0.
- Les cartes n'ont plus d'ombre portée, qui donnait un fond inégal autour d'elles.

## 0.6.2

- Saisie semi-automatique des adresses : pendant la frappe, le champ d'adresse complète à partir de vos audits récents, d'une liste de sites connus et de suggestions en ligne (`inst` donne instagram.com), avec la liste des correspondances en dessous. Tab, → ou Fin garde la suggestion, ↑/↓ parcourent la liste, Échap la ferme. Les suggestions en ligne n'envoient que le nom saisi ; désactivez-les dans le menu de l'app avec Suggérer des sites en ligne.
- Le curseur clignote dans le champ d'adresse.
- Copier le rapport et Copier les conseils restent visibles dans les petites fenêtres : la liste de la barre latérale défile à la place.

## 0.6.1

- Données structurées : une vérification complète du JSON-LD. Elle indique la ligne exacte d'une erreur de syntaxe et la répare, vérifie chaque type et chaque propriété avec schema.org, applique les règles des résultats enrichis de Google (produits, articles, fils d'Ariane, recettes, événements, offres d'emploi, FAQ, établissements locaux, etc.), contrôle les dates, prix, devises, URL et notes, et compare le balisage avec ce que la page affiche.
- Chaque problème est accompagné de son correctif, d'une copie corrigée du bloc à recoller, et de blocs prêts à l'emploi pour les données structurées qui manquent à la page.
- Mode sombre : Présentation ▸ Apparence, ou suivre le système.
- Audits récents : retirez-en un avec son bouton ×, ou faites un clic droit pour l'ouvrir, le retirer ou tout effacer.
- Sur Mac, l'installation se fait depuis un DMG.

## 0.6.0

- Version française : Présentation ▸ Langue, ou suivre la langue du système.
- Boutons de copie dans Problèmes et correctifs : copiez un problème avec son correctif, ou une section entière.
- Les audits récents de l'écran d'accueil s'ouvrent d'un clic et indiquent quand ils ont été faits, ce qu'ils ont trouvé et le temps de chargement.
- Cliquez sur le logo 3CS dans la barre latérale pour revenir à l'écran d'accueil.
- Double-cliquez en haut de la fenêtre pour l'agrandir, comme dans les autres apps Mac.
- Champ d'adresse : Option ou Cmd+Retour arrière effacent un mot ou la ligne, double-clic sélectionne un mot, triple-clic sélectionne tout.
- Les nouveautés s'affichent après chaque mise à jour (cette carte).

## 0.5.0

- Mises à jour automatiques depuis les versions GitHub.
