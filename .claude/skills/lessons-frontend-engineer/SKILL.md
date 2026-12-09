---
name: lessons-frontend-engineer
description: What the frontend-engineer agent learned about this project in earlier work: commands, conventions and pitfalls. Read before working on this project as the frontend-engineer.
---
# Lessons for the frontend-engineer

Kept by Shipyard's orchestrator from real runs: each rule came from something that went wrong or had to be found out. Edit freely.

- `.dialog.soft` in styles.css has a fixed editor height; small dialogs need the `.compact` class
- The app has its own router, not react-router: navigate in-app with `navigate()` from api.ts or `Link` from components.tsx (plain href/target=_blank opens the browser in Tauri)
