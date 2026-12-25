# OMA Build Studio KVM Test

1. Copy this package into the KVM guest.
2. Build/run OMA Build Studio.
3. Check bottom version: omabuildstudio-v6 · v0.6.0.
4. Put sample/sampleapp-261224-v1.zip in the zip folder from config/config.example.json.
5. Rescan and confirm Sample App appears.
6. Confirm the DB starts empty except schema: db/schema.sql and db/studio-empty.db.

Internal Bufflo Studio is separate and unchanged.

7. Confirm there is no server-services menu and no buffsw/OMA admin buttons.
8. In Settings, confirm Auto-recognition, Forgejo, GitHub upload, and Google upload options exist; Forgejo/GitHub/Google are off by default.
9. With GitHub upload off, confirm GitHub publish buttons and screenshot upload are disabled and batch has no GitHub step. Turn it on in Settings and confirm they enable.
