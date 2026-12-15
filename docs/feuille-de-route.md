# Feuille de route

Windows est la référence pour la parité avec MobaXterm. iOS et Android reprennent les usages distants compatibles avec leurs plateformes. Cette première version partage Tauri et le rendu xterm.js entre les plateformes afin de tester le parcours de connexion. Le rendu mobile et l’intégration clavier devront être validés sur appareils avant le choix final du frontend mobile.

| Domaine | Prototype | Fonctions prévues |
| --- | --- | --- |
| Profils | Enregistrement local, édition, connexion rapide | Favoris, groupes, historique, import OpenSSH et MobaXterm, partage et synchronisation chiffrée |
| Terminal | Onglets SSH, raccourci de connexion, adaptation de la taille, touches de contrôle mobiles | Panneaux scindés, fenêtres détachables, recherche, coloration, journaux, raccourcis configurables, macros et commandes sur plusieurs sessions |
| Authentification et réseau | Mot de passe, clé privée, empreinte SHA-256 | Agent SSH, authentification interactive, bastions, proxys, tunnels locaux, distants et dynamiques, Mosh |
| Transferts et fichiers | Prévu | SFTP piloté depuis la session SSH, SCP, FTP/FTPS, S3, glisser-déposer, reprise, éditeur distant et comparaison |
| Bureau distant | Prévu | RDP, VNC, XDMCP, sessions web, redirections et serveur X11 intégré à Windows |
| Console locale | Prévu | PowerShell, CMD, WSL, outils Unix, gestion de paquets, console série, Telnet, Rlogin et Rsh |
| Outils | Prévu | Surveillance des hôtes et services HTTP, FTP, TFTP, SSH/SFTP et Telnet à la demande |
| Distribution | Installateur et ZIP portable configurés, mise à jour signée de l’installateur | Mise à jour du ZIP depuis Releases, Authenticode, publication App Store et Google Play, paramètres d’entreprise |

La parité se vérifie fonction par fonction sur la version de référence de MobaXterm. La matrice doit couvrir le comportement attendu, la plateforme, les dépendances, le scénario et le résultat. [Documentation de référence](https://mobaxterm.mobatek.net/documentation.html) · [Historique des versions](https://mobaxterm.mobatek.net/download-home-edition.html)
