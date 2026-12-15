---
layout: home
title: devctl
titleTemplate: Every local service has an owner

hero:
  name: devctl
  text: Every local service has an owner.
  tagline: Isolate, share and trace the dev services, containers and processes on your Mac, per project, worktree and folder, whether you started them or a coding agent did.
  image:
    src: /mark.svg
    alt: devctl
  actions:
    - theme: brand
      text: Get started →
      link: /install
    - theme: alt
      text: How it works
      link: /concepts
    - theme: alt
      text: View on GitHub
      link: https://github.com/pomaretta/devctl

features:
  - icon: 🧭
    title: A domain that names its owner
    details: "No more anonymous localhost:3000. Every service answers at <service>.<workspace>.<project>.<owner>.local, so you always know whose it is."
  - icon: 🧱
    title: Isolation without port juggling
    details: Each worktree or folder gets its own network namespace. Two branches can both run :8000 and :5432 side by side.
  - icon: 🤝
    title: Sharing on purpose
    details: A service is private to a worktree, shared by a project, or global to the machine. You choose which, per service.
  - icon: 🔎
    title: Traceability
    details: Every container and Mac process shows its project, workspace, owner, launcher and ports. Leftovers whose session ended or whose folder is gone are flagged.
  - icon: 🤖
    title: Built for coding agents
    details: An MCP server, instructions and session hooks for Claude Code, Codex, Gemini CLI, Kiro, Cursor and more. An agent can set up a project for you.
  - icon: 🫥
    title: Invisible to the repo
    details: Config lives in an untracked .devctl/ folder or in ~/.config/devctl. Nothing to commit, nothing for teammates to notice.
---

<section class="home-section">

## See who owns what

<p class="lead">Several projects, branches and agents at once. devctl keeps every one of them on its own domain and tells you what is still running, and why.</p>

<HomeTerminal />

</section>

<section class="home-section">

## Quick install

<p class="lead">A single native binary for macOS and Linux. No Python, no runtime.</p>

<ol class="steps">
<li>

### Install devctl

The installer puts `devctl` in `~/.local/bin`, adds `.devctl/` to your global gitignore and wires up the coding agents it finds.

```sh
curl -fsSL https://raw.githubusercontent.com/pomaretta/devctl/main/install.sh | sh
```

</li>
<li>

### Set up a project

In any repo, worktree or folder. Or ask your agent to **"set up devctl for this project"**.

```sh
devctl init
devctl service add postgres --image postgres:17 --port 5432 --env POSTGRES_PASSWORD=dev
```

</li>
<li>

### Run it

Your services come up on the workspace's own domain.

```sh
devctl up      # postgres.main.api.acme.local
devctl ls      # everything running, and who owns it
devctl ui      # the dashboard at http://devctl.local
```

</li>
</ol>

</section>

<section class="home-section">

## Works with your coding agent

<p class="lead">devctl recognises agent sessions, registers its MCP server and installs instructions for every agent the installer finds.</p>

<ul class="agents">
<li>Claude Code</li>
<li>Codex</li>
<li>Gemini CLI</li>
<li>Kiro</li>
<li>Cursor</li>
<li>opencode</li>
<li>aider</li>
<li>goose</li>
<li>amp</li>
</ul>

</section>
