# Exarca Agents

A personal desktop app for running a team of AI agents from different providers in one place. Every agent's chat is visible, as is what each agent reports to the lead, and every model, effort and permission can be changed in settings.

![Exarca Agents columns view (demo data)](docs/screenshot.png)

**You pick one model, the lead. The lead picks everyone else.**

- **The lead** (first column) has three cards: the What, its Activity (the steps it took) and your Chat with it. In a new project, write what you want in the What box and press **Send to lead** (no message needed); the lead asks clarifying questions when the answer would change the result, then saves the What and a short success checklist in the What card. The lead picker is above it (**Change lead** once the What is saved): any provider, model and effort.
- **Start run.** The lead reads the model scores and its own benchmark research (required before it can split anything), splits the work into separate parts that can run at the same time, and picks the best model for each part from any provider, with a reason that cites the scores.
- **One column per agent.** Each part gets its own agent and column, showing its part, its model, why it was picked, its chat, and (folded away) how it is working. Agents report only to the lead; they never talk to each other. The lead passes on what one part needs from another.
- **Final check.** When the lead says the work is done, the model the lead chose for it in the plan you approved reads the work against the What and lists issues by importance. It only flags them: it never fixes anything or sends work back. Then the lead's model writes the project report, unless you tell the lead otherwise.

### Questions about the app

Ask the lead in its chat: what a card means, why an agent is waiting, what to press next. It looks the answer up in the app's built-in guide, only when you ask, and asking never starts or changes a run. The macOS **Help** menu has a short Quick Guide you can read without a project or an AI, next to the Keyboard Shortcuts.

**Ask Help**, at the bottom of the sidebar (or **Help → Something Not Working?**), opens a page of written fixes that needs no AI or project: signing in, usage limits, a lead that doesn't answer, being offline and so on. Under them you can ask an AI, apart from the lead, so it can help when the lead can't. You pick which connected AI answers under **Who answers**, and its model beside it (**Automatic** uses Sonnet for Claude and the app's usual model for the others), and your question goes to that one only: if it can't answer, the page says so and you can pick another. It only talks: it isn't given your project or the app's tools, and anything it asks to do is refused. It gets the app's guide, which AIs are connected and recent error messages, with keys, email addresses, folder paths and your user name taken out; your own question is sent as you typed it. The chat so far goes along with each question, also after you pick another AI.

### Settings (⚙)

The main page has your connected AIs, **When agents ask you**, **What agents can use**, the optional key for model scores, and the look. The rest is under **Advanced**, and works well as it is:

- **Show me the plan first** (on by default): the lead's parts, models and reasons wait for your OK as a card, every time it sets up or changes the team. Turn it off to let the lead start straight away.
- **Stop an AI after … messages**: a safety stop for agents that keep sending each other work and reports in one run (30 each, unless you change it).
- **Final check**: the model the lead chose in its plan, unless you pick one.
- What agents may do without asking, the About me note, your own rules, more folders to read or change, and upkeep.

Actions the app recognises as risky (deleting, sending things off the Mac) ask first, as cards in the column of the agent that asked, until you allow them for the project or choose full access.

### Notes

**Team | Notes** at the top of the window (⌘1 and ⌘2). Notes shows the project's story from left to right: **You asked** (the goal and attached files), **They found**, **Decided** (with anything waiting for you, which you can answer there) and **Made** (the files in `output/`). Each card says in one line what its note says. Click one to read it and light up what it was built on and what it led to.

- The search box (press `/`) looks through the full text of every note. The names above the columns show one agent's cards, or yours.
- What you wrote or decided is on warm sand cards with a small person.
- Agents say what each note was built on, in one line, and which files they made. Without that (older projects), the lines come from the links in the text.
- Reading only: the page never changes a note.

### Team vault

Each project has a shared vault: plain Markdown files in `team-vault/` inside the project folder, which the Notes page shows and any text editor opens. Agents read `Index.md` first.

- `Index.md`: the What, the checklist, rules, the team with each agent's part, and links to every page. The hub keeps it up to date.
- `Agents/`: one page per agent: its part, its model and why the lead picked it, its task, and what it found and made.
- `Decisions/`, `Notes/`: choices that matter to the whole project, and research worth keeping.
- `Model scores.md`, `Model research.md`, `Final check.md` and `Report.md`.

### Model research

Before it splits the work, the lead searches the web for the newest benchmark results on every model you can use and writes down which model is best at which kind of work. The app refuses to split anything until that is saved with scores from at least 5 independent sites, each score with its date and link. The sites: Vals.ai, Epoch AI, Arena (its open dataset), SWE-bench, Terminal-Bench, LiveBench and Scale Labs, plus Artificial Analysis when you've added your own key. The app checks that the pages it links on those sites exist. The labs' own posts can be cited too, marked self-reported, but don't count towards the 5. If the app has refused a lead's research three times, it takes the next try with its gaps written down and has it done again after a day, so the work isn't held up.

If fewer than 5 have scores for your models, the lead has to account for every site on the list, and each one that is down or has none of your models is noted as skipped, so an outage never holds up a project. The app takes the lead's word for why a site was skipped, except for Vals.ai when it has those scores itself. The research is shared by every project and reused for a week, or until a model comes out that it doesn't cover; if fewer than 5 sites had scores, it's done again after a day.

The list only has sites whose terms and robots.txt don't rule out automated reading (checked December 2026). Agents are told not to read artificialanalysis.ai, arena.ai, lmarena.ai or arcprize.org, and links to them are refused.

### Model scores

Once a day the app fetches benchmark scores into `team-vault/Model scores.md` in every project, so leads choose models from current numbers rather than from what they remember from training. It lists only the models your connected Claude Code, Codex, Antigravity and Grok Build offer.

- [Artificial Analysis](https://artificialanalysis.ai/) free data API: intelligence, coding and agentic indexes, price and speed. Needs your own free key, pasted in ⚙ under **Model scores** and kept in the Mac's Keychain; no key comes with the app. Its terms make the free data for your own internal use, with credit: don't publish the table or pass it on. Removing the key removes the scores fetched with it; numbers a lead quoted in its own text stay until the research is next done.
- [Vals.ai](https://www.vals.ai/benchmarks) public benchmark pages: the Vals Index, Terminal-Bench, SWE-bench, Vibe Code Bench, ProgramBench, GPQA, MMMU, and the finance and legal indexes.
- Checked by the team: numbers a lead confirmed on a source page with `add_model_score`, for example from a vendor chart you attached. Numbers a company publishes about its own model are marked self-reported.

The lead reads the note before splitting the work, and each part's `why` cites the scores.

### Usage

The **Usage** pill in the header shows your tightest plan limit, and clicking it opens a breakdown:

- **Plans.** 5-hour and weekly limits for Claude, Codex and Antigravity, and Grok's weekly or monthly limit, read from the official tools with your existing sign-ins, with no model turns and no API keys:
  - Claude Code: the `get_usage` request of Claude Code's SDK protocol.
  - Codex: Codex's own session logs (`~/.codex/sessions`), as of your last Codex turn.
  - Antigravity: `agy usage --json` (Antigravity 1.5.22 or newer), with Gemini and Claude/GPT counted separately.
  - Grok Build: `grok usage --json`, or where that can't tell yet, the request its own `/usage` screen makes (Grok Build 1.0.122 or newer). When Grok doesn't say how much is used, the card says so and links to your Grok account.

  Claude and Antigravity are checked at most once a minute, Grok every two minutes.
- **Each agent.** Turns today and in total, tokens in and out, how full its context window is, and the cost the agent reports. These come from ACP `usage_update` messages and token counts at the end of each turn, when the agent sends them. Each agent's panel shows the same numbers in one line.

Agents that run on a plan draw cost from that plan; they aren't billed separately.

### Connecting agents

Exarca Agents uses the official tools you already sign in to with your plans, with no API keys. The first time it opens with none of them ready, the app shows **Connect your AIs**: one button each. It runs the company's own installer, then its own sign-in page in your browser, and turns to **Connected** by itself. **Connections** (bottom left) shows the same any time. One is enough; a new project picks its lead and final check from the ones you have. **Disconnect**, next to each one, makes the app stop using it: a run it has a part in stops, and your projects and chats stay. To use another account, tick the box that also signs out (this signs the tool out on the whole Mac, in Terminal too), then press Connect. The ones you can connect:

- Claude Code (Claude plan) through `claude-agent-acp`
- Codex (ChatGPT plan) through `codex-acp`
- Antigravity (Google AI plan) through `agy acp`
- Grok Build (Grok plan) through `grok agent stdio`

Any of them can be the lead, do parts, make the final check and use the shared notes. Grok Build starts from a folder of the app's with the app's own settings and a copy of your sign-in, because the settings in `~/.grok` can let it delete files without asking. Your own Grok Build keeps its settings; the two can sign each other out if the sign-in changes when it's renewed. The models it lists depend on your Grok plan.

The connectors for Claude Code and Codex come from npm, at the version this release was tested with (`crates/hub-core/src/connectors.rs`; raise it for a release), so an older copy already on your Mac isn't used. When a newer one is out, an Update button shows under Connections. The app first checks that it starts and lists its models, and otherwise keeps the old one.

The connectors need Node.js. If your Mac has none (or one too old for Claude's), the app gets the official build from nodejs.org, checks it against a checksum built into the app, and keeps it in its own data folder. Nothing else on the Mac uses it, and agents can't change it. Your own Node.js is used when you have one that's new enough; with one older than 22, Claude's agents run on the app's, also for commands in your project.

**+ Add an AI**, in ⚙ or under Connections, adds others in one of three ways: an agent installed on your Mac (tested with OpenCode; others that speak [ACP](https://agentclientprotocol.com) may work), a service with an API key (OpenRouter, or any OpenAI-compatible address), or a free model on this Mac (Ollama, LM Studio). Agents can read the project; the other two only chat. Exarca Agents tests it with one short question, and from then on the lead can give it parts by its name.

Added AIs are **read-only** unless you turn that off in a project's ⚙ (Advanced, Agents). The hub refuses their changes, and on a Mac the wall does too, so it holds for agents that write files without asking. With it off, an added agent may still skip questions that its own settings allow. They run in the wall even in a project where agents can use your whole Mac, can read their own settings and sign-in but not change them, can't read the other tools', and never see the About me note while that's on. A key, if one is needed, is kept in the Mac's Keychain, not in projects or the app's database, and is sent only to the address it was saved for. (Keys saved by older versions move there the first time the app starts.)

An added agent writes to a private folder instead of its usual ones, so it can't plant something that your own copy of it would run later. Some, such as OpenCode, get a copy of your sign-in there. If a sign-in changes each time it's renewed, the app's copy and yours can sign each other out; keys don't have that problem. Another agent that has to write in its usual folders may not start.

The lead picks each agent's model and writes its task. You can still change any agent's model and effort in its settings, and whether it can work in the project or only read it (added AIs only read, unless you allowed more).

### When agents ask you

Inside the wall agents build, run and edit freely. They ask before commands that delete files, push code, publish or upload, and before sending a sound file to Google or OpenAI to be listened to. The app recognises such commands from a list, so it can miss one. Each card offers **Allow once**, **Allow … for this project** and a no. Per project, ⚙ → **When agents ask you** has:

- **Before risky things** (the default), with a switch under Advanced for each kind of thing you allowed for the project.
- **Never (full access)**: agents go ahead without asking. The wall and the read-only rule stay as they are, and deleting something online still asks.

No agent can open or control other apps from inside the wall, asked for or not. Scripts and apps among the results are shown in Finder instead of opened. Codex can't ask from inside the wall, so the commands on its list are refused until you allow them. The app sees what an agent asks for and the tools it provides itself; an agent that opens a sound file with its own built-in reader, without asking, isn't caught.

### What agents can use

- **Only this project** (the default): every agent runs inside the macOS wall. macOS blocks your other files, except a few folders the agents' tools need. This is strong protection, but not perfect.
- **My whole Mac**: after a warning, agents in this project can reach everything you can, and control other apps. macOS may ask you before the first time one does. Claude is set to ask you before it runs a command that changes something, and Codex before it changes anything outside the project or uses the network, whatever **When agents ask you** says. Settings in the project's folder can't turn that off, but your own Claude and Codex settings count, and nothing stops an agent that doesn't ask. Switching back stops the running agents, and they start again inside the wall.

A project folder you open again starts on the first, asking, with no extra folders: its settings came with the folder, maybe from someone else.

## How it works

```
React UI  <-- Tauri events/commands -->  Rust core (hub-core)
                                           |-- SQLite: projects, agents, every message
                                           |-- ACP client --> claude-agent-acp / codex-acp / agy acp / grok / custom
                                           |-- OpenAI-compatible chat loop (free/local models)
                                           '-- team bus (localhost HTTP) <-- exarca-agents --hub-bus (MCP server given to each agent)
```

Agents reach the hub only through its MCP tools, so nothing happens in a hidden terminal. The lead has `set_what`, `split_work`, `save_model_research`, `message_agent`, `list_team`, `ask_owner`, `finish_run`, `app_guide` and the shared ones; every other agent gets only the shared ones (`read_vault`, `write_vault_note`, `add_model_score`, `listen_to_audio`, `suggest_about_me`, `request_connectors`), and its replies go to the lead.

`listen_to_audio` lets an agent hear up to 3 audio files from the project. Gemini agents hear through Antigravity. Codex agents hear through GPT Astra: the hub runs `codex exec --enable file_backed_tool_audio` once, read-only, in a temp folder holding mono copies of the files, so it uses your ChatGPT plan with no API key and doesn't change your Codex settings. This sends the sound to Google or OpenAI, so it asks you first (see above); the answer then reaches the agent as a message.

| Path | What it is |
| --- | --- |
| `crates/hub-core` | Projects, agents, roles, store, ACP client, team bus, the lead, the split and step-ins (`team.rs`), model research (`research.rs`), agent detection |
| `crates/hub-bus` | The MCP server agents use to reach the team bus |
| `src-tauri` | Desktop app shell and commands |
| `ui` | React + TypeScript interface |

## Set up on your Mac

You need Rust, Node 24.15 or newer (22.22.2 or newer also works), and Xcode Command Line Tools (`xcode-select --install`).

Install and sign in to the agents you want. The app can do this for you (**Connect your AIs**), or run these in Terminal:

```sh
claude            # Claude Code: sign in with your Claude plan, then quit
codex login       # Codex: sign in with ChatGPT
agy login         # Antigravity: sign in with Google
grok login        # Grok Build: sign in with your Grok account
```

Then, in this folder:

```sh
npm run setup     # installs the UI and Tauri CLI
npm run dev       # builds and opens the app
```

`npm run build` makes `Exarca Agents.app` and a `.dmg` under `target/release/bundle/`. It needs macOS 13.5 or later, the oldest version its Node.js runs on, and the build is for the kind of Mac it was made on (Apple silicon or Intel).

### A download for other Macs

`scripts/release-mac.sh` builds the app and signs it with an Apple Developer ID certificate (paid Apple Developer Program). The app isn't uploaded. `scripts/release-mac.sh --notarize` then sends the signed app to Apple's notary service and makes the `.dmg` to share. The one-time setup is at the top of the script; the certificate's key and the notary login stay in your Mac's keychain. The result runs on Macs with the same kind of chip as the one that built it.

## Voice typing

Every message box has a mic button (except when you edit a message you already sent): click it (or press ⌃M while typing in that box), talk, click or ⌃M again, and the words land in the box for you to edit and send (Esc cancels). Speech is turned into text on your Mac by Whisper large-v3-turbo, OpenAI's open-source speech model (run with whisper.cpp, using the Mac's GPU), so it's private, free, and doesn't touch your AI plan limits. It works in 99 languages and detects which one you're speaking.

- The first click offers a one-time download of the speech model (about 870 MB) into the app's data folder.
- macOS asks once for microphone access. If you said no, turn it on in System Settings > Privacy & Security > Microphone.
- Building needs CMake. `npm run dev` and `npm run build` fetch it into `~/.local` if it's missing.

## Costs and terms to know

- **Claude**: since 15 June 2026, Claude Code run from another app draws on your plan's monthly Agent SDK credit, not your chat limits. Do not set `ANTHROPIC_API_KEY`; the hub removes it when starting Claude so it cannot bill the API by accident.
- **Codex**: Sign in with ChatGPT is allowed for local, personal apps and counts against your ChatGPT plan's limits.
- **Antigravity**: Google's terms allow wrapping `agy` over ACP; they forbid using it as a raw model behind another agent loop. The hub only runs it as a whole agent.
- **Grok Build**: SpaceXSI offers `grok agent stdio` for use from other apps. It counts against your Grok plan; the app removes `XAI_API_KEY` so a paid key isn't billed by accident, and turns off Grok's usage reports and its uploads of sessions and whole repositories for the agents it starts. What an agent reads for its work still goes to its AI, as with the others.
- **Free models**: hosted free tiers may train on what you send. Keep the read-only rule on for them, and keep private projects off them.
- **The final check and the project report** each start a short session with their model, so they use the same plan allowances as above.
- No GitHub Actions or other paid services are used; everything builds and runs on your Mac.

## Tests

```sh
cargo test --workspace
npm --prefix ui test
```

The tests cover the store, the lead's split and the per-agent message limit, rule guardrails, the final check, the model research a split needs, a real MCP round trip through the `hub-bus` binary, and an end-to-end ACP session against a fake agent (needs `python3`). The second command tests the page in a pretend browser, with a stand-in for the Rust side.

## Licence

Copyright 2026 Exarca. Exarca Agents is licensed under the [Apache License 2.0](LICENSE). If you pass on the app or something built from its code, keep the [NOTICE](NOTICE) with it, as the licence asks. The licence doesn't cover the Exarca name and logo.

The open-source software it contains keeps its own licences: `src-tauri/THIRD-PARTY-LICENSES.txt` holds their texts. The build puts it inside the app, and ⚙ → **Advanced** → **Open-source licences** shows it. After adding, removing or updating a dependency, run `node scripts/licenses.mjs` to rewrite it; `scripts/check.sh` fails while the list is out of date.

## Not built yet

A shared task board, scheduled runs, phone access, and agents sharing work directly with each other (by design they report only to the lead).
