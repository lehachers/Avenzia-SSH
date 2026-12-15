# Avenzia SSH

Avenzia SSH est un espace de travail pour gérer ses connexions distantes. Ce prototype comprend des profils locaux, des terminaux SSH par onglets, l’authentification par mot de passe ou clé privée avec phrase secrète et la vérification des empreintes SHA-256 des hôtes. Il partage un moteur Rust entre Windows, iOS et Android. [Voir le périmètre et les jalons](docs/feuille-de-route.md).

## Windows x64

Les versions publiées proposent deux téléchargements. [GitHub Releases](https://github.com/BestGameClips/Avenzia-SSH/releases)

| Distribution | Fichier | Profils et mises à jour |
| --- | --- | --- |
| Installable | `Avenzia-SSH-*-windows-x64-setup.exe` | Installation NSIS pour l’utilisateur courant. Les profils résident dans les données locales de l’application. Les versions publiées vérifient les mises à jour signées au démarrage et proposent leur installation lorsque les sessions sont fermées. |
| Portable | `Avenzia-SSH-*-windows-x64-portable.zip` | Extraire le ZIP dans un dossier accessible en écriture et lancer `Avenzia SSH.exe`. Conserver `portable.flag` à côté de l’exécutable. Pour mettre à jour, fermer l’application et remplacer les fichiers du ZIP en conservant le dossier `data`. |

WebView2 Runtime est requis. Les profils enregistrent l’adresse, le port et l’utilisateur. Les mots de passe et les clés privées restent en mémoire le temps nécessaire à l’authentification. En cas de rotation légitime de la clé d’un serveur, vérifiez l’empreinte auprès de son administrateur avant de modifier l’entrée correspondante dans `hosts.json`, application fermée.

## Développement

Le frontend requiert Node.js 24. Le moteur et les applications requièrent Rust stable. Les prérequis natifs sont détaillés dans la documentation Tauri. [Prérequis de compilation](https://v2.tauri.app/start/prerequisites/)

```sh
npm ci
npm run build
cargo test --locked -p avenzia-ssh-core
npm run tauri dev
```

`npm run dev` affiche l’interface dans un navigateur. Les connexions et le stockage des profils passent par Tauri dans l’application.

La CI Windows produit un installateur et un ZIP portable téléchargeables depuis l’exécution du workflow. La CI mobile est configurée pour produire un APK Android de test ARM64 et une archive iOS de compilation sans signature. Les certificats et comptes Apple et Google seront requis pour distribuer les builds mobiles en dehors de la CI.

## Publication Windows

1. Générer la paire dédiée à la mise à jour et sauvegarder la clé privée dans un emplacement protégé.

   ```sh
   npm run tauri -- signer generate -w /chemin/prive/avenzia.key
   ```

2. Renseigner `AVENZIA_UPDATER_PUBLIC_KEY` comme variable Actions avec la valeur du fichier public. Enregistrer `TAURI_SIGNING_PRIVATE_KEY` comme secret Actions avec le contenu du fichier privé. Si la clé est protégée par un mot de passe, ajouter le secret `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Garder la même paire pour les prochaines mises à jour. [Guide de signature Tauri](https://v2.tauri.app/plugin/updater/#signing-updates)
3. Aligner les versions dans `package.json`, `package-lock.json`, les manifestes Cargo, `Cargo.lock` et `src-tauri/tauri.conf.json`. Pousser un tag stable correspondant, par exemple `v0.1.0`. L’action publie les deux distributions, les sommes SHA-256 et le manifeste de mise à jour.

La signature Tauri vérifie le paquet téléchargé par le mécanisme de mise à jour. La signature Authenticode de l’exécutable et de l’installateur est une étape distincte prévue avant la distribution de production.
