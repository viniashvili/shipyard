# Simplify Shipyard: plan

Goal: define your agents once, give Shipyard any task, get back checked work you accept or reject.
Three nouns in the UI: **Team** (your agents and the order they work in), **Task** (what you asked for),
**Result** (what came back).

## Done on the `simplify` branch

- Plain words: board columns Working / Needs you / Ready to merge / Merged; "Inspection" is "Needs you";
  "Launch" is "Accept & merge". The ship theme stays in the name and logo.
- Fewer choices: follow-ups size themselves (no Small/Full picker); the built-in `feature` workflow pauses
  once, at the plan, instead of twice.
- Proof with zero setup: without a `testCommand`, Shipyard detects one (npm typecheck/test, cargo test,
  pytest; root or first-level folders).
- Notices: when a task turns Needs you, Ready to merge or Stopped with a problem, a notice with **Open**
  appears anywhere in the app; the window title counts tasks waiting for you.
- One **Team** tab (Agents, Workflows, Skills) instead of three tabs.

## Next, in order

1. **One thread per task.** Today a request spans Chat, a proposal card, the run page, the follow-up box
   and Accept & merge. Make the task page a conversation: the request, a plan card with
   [Looks good] [Change…], progress, a result card with the diff and checks and [Accept & merge] [Discard];
   replying is the follow-up. The project chat starts tasks and links to their threads.
2. **A self-sizing default team.** Triage already picks small or full for follow-ups; do the same for new
   tasks so one default team covers a typo and a feature. Hide workflow choice behind Advanced.
3. **Team page centered on agents.** An ordered list of agent cards (role, instructions, tools, model) with
   "pause here for me" toggles *is* the workflow; YAML, include, partial workflows, model routing and
   skill setup move under Advanced. Built-in agents become templates you copy in.
4. **System notifications** in the desktop app (Tauri notification plugin) for Needs you / Ready / Stopped.
5. **Cost and time.** An estimate before a task starts, spend after, and a per-task budget cap.
6. **Safety.** Agents run shell commands as you: add a sandbox or container mode for untrusted repos,
   and say so clearly in the UI until then.
7. **Scoreboard.** Tasks accepted vs discarded, checks passed, time and cost per task, to see whether
   Shipyard is beating plain Claude Code on your work.
