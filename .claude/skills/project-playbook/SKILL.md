---
name: project-playbook
description: Lessons learned in this project from earlier work: commands, conventions and pitfalls. Read before changing this project.
---
# Project playbook

Kept by Shipyard's orchestrator from real runs: each rule came from something that went wrong or had to be found out. Edit freely.

- Check the throwaway-server port is free before `serve` (`lsof -i :4399`); if it's taken, use another port, or curl silently hits the other process's data
