# Androi Store

The server of Androi Store, the app in iOS under [Androi](https://github.com/RanPray/Androi). It reads `apps.json` when it opens; `index.html` is
an empty white page.

To add an app, put its IPA into the GitHub release with the tag `store` (not into this branch) and an entry into `apps`. That release must be marked
**"Set as a pre-release"**: Androi takes the latest full release of this repository for its own update.

```json
{
  "name": "App",
  "bundleIdentifier": "com.example.app",
  "developerName": "Its maker",
  "subtitle": "One line",
  "localizedDescription": "What it is",
  "iconURL": "https://example.com/icon.png",
  "versions": [
    { "version": "1.0", "minOSVersion": "16.0", "size": 12345678, "downloadURL": "https://example.com/app.ipa" }
  ]
}
```

The store shows a text in iOS's language where the list has it, else the plain one. An app, a version and a notice may carry:

```json
"translations": { "id": { "subtitle": "Satu baris", "localizedDescription": "Apa ini" }, "ja": { "subtitle": "一行" } }
```

(`title` and `caption` for a notice.) Codes: en, id, ms, de, es, fr, it, pt-BR, ru, tr, vi, ja, ko, zh-Hans, zh-Hant.

An app for Safari, such as a game on itch.io, has an address instead of versions:

```json
{ "name": "App", "bundleIdentifier": "com.example.web", "developerName": "Its maker", "subtitle": "One line", "iconURL": "", "websiteURL": "https://example.com/" }
```

The newest version stands first. A notice goes into `news`: `{ "title": "", "caption": "", "date": "2026-12-30", "imageURL": "", "url": "" }`.

The store shows the first 16 notices (the first 4 before 0.4.1), the newest date first. With `appID`, a notice opens that app of any server. A caption has room for three lines.

Pictures come from jsDelivr, which keeps a file for 12 hours: give a changed picture a new name. `images/christmas.jpg` is a photo from [Unsplash](https://unsplash.com/license) (Unsplash License); `images/signal.png` is the icon of [signal](https://github.com/ryohey/signal) (MIT); the others are screenshots of Androi.

Only apps that may be passed on: your own, open source, or with their maker's permission.
