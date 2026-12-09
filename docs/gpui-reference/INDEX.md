# React UI reference screenshots

1280x800, each page in `-dark` and `-light`. Captured from a throwaway server (scratch ORCH_HOME, one empty scratch git project "tmp.GqTJvQz2jG" with one empty "New chat", empty custom group "Frontend", built-in agents/skills only). No runs and no chat messages exist (no paid calls), so run pages and populated chats/boards are not captured.

| File prefix | State |
|---|---|
| board | Board (/): four empty columns (Working, Needs you, Ready to merge, Merged), "No tasks yet" |
| project | Project, Chat tab (/projects/:id): chat list left, empty chat with suggestion chips, composer |
| project-board | Project, Board tab, empty |
| project-team | Project, Team tab (/agents) |
| project-settings | Project, Settings tab |
| crew | Crew page (/crew): "nothing working", no runs |
| library-agents | Library, Agents tab, grouped built-in agent cards, empty "Frontend" group |
| library-skills | Library, Skills tab (/library?tab=skills) |
| settings-general | Settings > General (appearance, behaviour) |
| settings-workspace | Settings > Workspace |
| settings-connections | Settings > Connections |
| palette | Command palette (Cmd+K) open over the Board, empty query |
| modal-add-project | "Add project" modal over the Board |
| menu | Dropdown menu (group "..." actions: Rename / Delete group) on Library > Agents |

Theme was set via PUT /api/settings `{theme, reducedMotion:true}` (see web/src/appearance.ts). `tokens.md` is separate.
