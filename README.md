# Androi Store

The server of Androi Store, the app in iOS under [Androi](https://github.com/RanPray/Androi). It reads `apps.json` when it opens; `index.html` is
an empty white page.

To add an app, put its IPA into a GitHub release (not into this branch) and an entry into `apps`:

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

The newest version stands first. A notice goes into `news`: `{ "title": "", "caption": "", "date": "2026-12-30", "imageURL": "", "url": "" }`.

Only apps that may be passed on: your own, open source, or with their maker's permission.
