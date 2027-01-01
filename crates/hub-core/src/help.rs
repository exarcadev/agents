//! The app's built-in guide. The lead reads it with the `app_guide` tool, only
//! when the owner asks how the app works, so it costs nothing until then.
//! The short Quick Guide in the Help menu is in the UI (`Guide.tsx`).

use anyhow::Result;

use crate::hub::Hub;
use crate::model::*;

/// How Exarca Agents works, in plain words. Generic: nothing about any one user.
pub const GUIDE: &str = "\
Exarca Agents runs a team of AI agents (Claude Code, Codex/ChatGPT, Antigravity/Gemini, Grok Build/Grok) on one project folder.

How a project works: the owner picks one model, the lead, and the lead does the rest.
1. The lead (first column): three cards, the What, Activity (the steps the lead took) and Chat (with the lead). In a new project the owner writes what they want in the What box and presses Send to lead (no message needed); the lead asks clarifying questions when the answer would change the result, then saves the What and a success checklist, shown in the What card. The lead picker sits at the top of the column (any provider, model and effort); once the What is saved, Change lead opens it. Edit on the What card changes the What directly; during or after a run the lead is told and updates the parts (after a finished run, that starts it again).
2. Start run (top bar): the lead reads the Model scores note, splits the work into separate parts and picks the best model for each part from any provider, with a reason that cites the scores. Each part gets its own agent and its own column, showing its part, its model and why it was picked. Parts run at the same time; a part that needs another part's result waits until the lead has it.
3. Each agent reports only to the lead: its reply at the end of each turn goes to the lead. Agents never talk to each other; the lead passes on what one needs from another. The owner can still message any agent from its column.
4. When every checklist item is met, the lead finishes the run. A final check reads the work against the What and lists issues by importance. It runs on the model the lead chose for it, aiming for the best one for that job from any provider; the plan card names it with the reason, so approving the plan approves it (without a plan, the lead's own model does it); the owner can pick one in ⚙, Advanced, Final check, or tell the lead. It never uses an AI the owner told the lead not to use while there's another. It only flags: it never fixes anything or sends work back. Its list is in the Final check column and in Notes. Then the lead's own model writes the project report, unless the owner told the lead to have another model write it (there's no setting for that).

Settings (⚙): the main page has the connected AIs with \"+ Add an AI\", When agents ask you, What agents can use, the Model scores key and Appearance. Everything else is folded under Advanced at the bottom, and works well as it is. Under Advanced, Runs: \"Show me the plan first\" (on by default) shows the lead's split (parts, models, why) as a card before anything starts; \"Pause near a plan limit\" (on by default) pauses a run above 90%; \"Stop an AI after\" (30 messages by default) is a safety stop for agents that go back and forth: it counts messages from other agents in one run, not the owner's, and past that many the agent stops. Agents: About me, Your rules (what every agent in this project must follow), whether AIs the owner added are read-only, and more folders to read or change. Upkeep: daily model scores, temporary files and the open-source licences. \"Final check\" changes its model. The lead's model writes the report, and agents move to the newest version of each model by themselves; something else set in an older version still counts and shows there, so it can be undone.

Cards (\"needs you\" button in the top bar): the lead's questions, the split (when approval is on), risky actions, stuck agents, notices and About me suggestions. Actions the app recognises as risky (deleting, sending things off the computer, sending a sound file to Google or OpenAI to be listened to) ask first. Each such card has Allow once, Don't allow and, where it applies, an \"Allow … for this project\" button, which stops that kind of question in this project.
How often agents ask (⚙ → When agents ask you), per project: \"Before risky things\" is the default. Under Advanced, \"Without asking you, agents may\" has a switch for each kind of thing: delete files, send things off this Mac, send sound files. Turn one off to be asked again. \"Never (full access)\" lets agents go ahead without asking. It doesn't open anything else: What agents can use and the read-only rule stay, and deleting something online still asks. A project folder that's opened again starts out asking, with only this project open and no extra folders.

What agents can use (⚙ → What agents can use), per project: \"Only this project\" is the default. Every agent then runs inside the macOS sandbox (Apple's sandbox-exec, the wall): macOS blocks the owner's other files, except a few folders the agents' tools need, and no agent can open or control other apps, even when asked to: the owner opens things. This is strong protection, but not perfect. Under Advanced, \"More folders to read\" adds outside folders agents may read and run (an app, a sample library), and \"More folders to change\" adds ones they may also edit or delete in (a copy is safer). \"Blocked attempts\" lists what was refused, once there is any. \"My whole Mac\" (the app warns first) lets agents open, change and delete things anywhere on the Mac and control other apps. macOS may ask the owner the first time an agent controls an app; if they said no, it's in System Settings > Privacy & Security > Automation. Agents are then told to ask before deleting or sending, whatever When agents ask you says, but macOS doesn't stop them if they don't. AIs the owner added stay in the wall while they're read-only. Switching back stops running agents that are outside the wall; they start inside it with their next message.
Each time an agent starts inside the wall, the app asks macOS whether that agent's process is really sandboxed; a running agent shows \"🔒 Walled in\" when macOS confirms it. If macOS doesn't confirm it, the agent is stopped before doing anything and a red \"Stopped for safety\" message appears on the agent's column, with Retry (it checks again and resumes the same task). If Retry keeps failing: quit and reopen the app, and make sure the app is up to date; the agent won't run unwalled. Owners can also check in Activity Monitor (View > Columns > Sandbox: Yes).
Inside the wall agents run commands, installs and builds in the project without asking. Claude, Gemini and Grok still ask before commands that delete files, push code, publish or upload, unless the owner allowed that for the project. The app recognises such commands from a list, so it can miss one. Codex can't ask from inside the wall, so until the owner allows it for the project the commands the app knows for deleting, git push and publishing are refused (that list can miss one too): it says what needs doing and the owner (or a Claude, Gemini or Grok agent, which asks first) does it. Exception: each project has a scratch folder, .exarca-agents/scratch, for throwaway files (builds, virtualenvs, test copies). Any agent may delete inside it without asking, and it is emptied when a run ends.
Account connectors: Claude agents don't load the connectors on the owner's Claude account (Google Drive, Docs and so on) unless the owner allowed it for the project. Claude's built-in tools that reach the account (Artifact, which publishes pages to claude.ai; DesignSync; RemoteTrigger for cloud scheduled tasks) are off with them. It's off by default. When the work needs one, a Claude agent can ask with a card; Allow turns it on for that project, and a switch to turn it off again then shows in ⚙ → Advanced → Agents.
Connecting Claude, ChatGPT (Codex), Gemini (Antigravity) or Grok (Grok Build): press Connect next to it under Connections (bottom left). The app runs the company's own installer, gets Node.js for itself if the Mac has none, then opens the company's sign-in page in the browser; the row says Ready once it works. One is enough. If a step fails, the window offers to do it in Terminal instead. Claude and Codex work through a small connector that comes with a version tested for this app. When a newer one is out, an Update button shows in that row under Connections: it can bring newer models. The app first checks that it starts and lists its models, and otherwise keeps the old one. Disconnect (in ⚙ under Your AIs; pressing Ready in that row under Connections has it too) makes the app stop using an AI: it asks first, a run that AI has a part in stops, and projects and chats stay. Its tool stays signed in unless the box \"Also sign out, to use another account\" is ticked; that signs the tool out on the whole Mac, in Terminal and other apps too. To switch accounts: tick it, then press Connect and sign in with the other account, checking on the page which account the browser uses. Any of the four can be the lead. Grok runs with the app's own settings, not the owner's, because the owner's own could let it delete files without asking; its models depend on the owner's Grok plan.\n\
Other AIs: \"+ Add an AI\" (in ⚙ under Your AIs, and under Connections at the bottom left) has three ways: Connect an agent (OpenCode is found when installed; another ACP agent by its command), Use an API key (OpenRouter or another OpenAI-compatible address), Use a free model on this Mac (Ollama, LM Studio). The app tests it with one short question, then the lead can give it parts in any project by its name; the owner can also just ask the lead to use it. It can't be the lead. Ones reached by an address only chat: they can't open files. Agents such as OpenCode can read the project. Both are read-only while \"AIs you added are read-only\" is on (the default, in ⚙ → Advanced → Agents): the wall refuses every change to the project, whether or not it asks, and it runs in the wall even where agents can use the whole Mac. They never get the About me note while that rule is on. Its key, if it needs one, is kept in the Mac's Keychain and sent only to that AI's own address. Click it under Connections, or Change next to it in ⚙, to change or remove it.
Appearance (⚙, for the whole app): the app icon's style and colour (the look follows it), the background (a shade, or the owner's own picture with My image), how see-through it is, and the chat's text size.
Temporary files (⚙ → Advanced → Upkeep): build files can be cleared by hand, and when a run stops.
Projects (sidebar): the + beside Projects (or \"+ New project\" while there are none) takes a name and a folder. Right-click a project to show it in Finder, rename, move, archive (or unarchive) or delete it. Archived projects are listed under Archived, just above Connections; click either heading to close or open its list; point at one for its Unarchive button.

Questions about the app: the owner asks the lead in its Chat, before, during or after a run. Asking never starts or changes a run.
When something isn't working: Ask Help at the bottom of the sidebar, or Help menu > Something Not Working?, opens a page with written fixes that needs no AI or project (signing in, usage limits, offline, a lead that doesn't answer, Stopped for safety, voice typing). Under them, Ask Help answers questions about the problem, apart from the lead. The owner picks which connected AI answers under Who answers, and its model beside it (Automatic lets the app pick); the question goes to that one only, and if it can't answer, the page says so and they can pick another. It sees the guide and recent error messages, not the project's work. When the lead stops with an error, Change lead and that page are offered in its column.

Notes (Team | Notes at the top of the window, or ⌘1 and ⌘2): the project's story from left to right in four columns. You asked: the goal and attached files. They found: notes and one card per agent. Decided: decisions, and anything waiting for the owner, which can be answered right there. Made: the files in output/. Click a card to read it and light up what it was built on and what it led to. The search box (press /) looks through the full text of every note, and the names above the columns show one agent's cards, or the owner's. Cards in a warm sand colour with a small person are what the owner wrote or decided. Notes is for reading: it changes nothing. The lines come from what agents say each note was built on, so older projects have fewer.

Where the notes are kept: team-vault/ in the project folder, plain Markdown files any text editor opens. Index.md (read first), one page per agent in Agents/ (its part, model, why, and what it found and made), decisions, notes, Model scores, Final check and Report.

Model scores: once a day the app fetches benchmark scores into team-vault/Model scores.md in every project. Sources: Artificial Analysis's free data feed (needs a free key from artificialanalysis.ai, pasted in ⚙ under Model scores; it's kept in the Mac's Keychain), Vals.ai's public benchmark pages, and the lead's own model research: before it splits the work, it looks up every model the owner can use on independent sites (Vals.ai, Epoch AI, Arena's open dataset, SWE-bench, Terminal-Bench, LiveBench, Scale Labs) and writes which model is best at which kind of work (team-vault/Model research.md). The app refuses to split the work until that has scores from at least 5 of the sites, each with its date and link; a site that's down or lacks the models is noted and skipped. It's reused for a week, or until a new model appears (a day if fewer than 5 sites answered). After three refusals in a row the lead's next try is saved with its gaps written down, also for a day, so the work goes on. It works without an Artificial Analysis key; with one, Artificial Analysis counts as one more site. Artificial Analysis's scores are for the owner's own use: don't publish them or pass them on. Only models the signed-in Claude Code, Codex, Antigravity and Grok Build list are included, so models the owner can't use stay off. The lead reads the note before splitting the work and gives a reason for each model it picks (shown on its column). If the owner attaches a benchmark screenshot, the lead checks it on the source page and records it with add_model_score; numbers from the model's own company are marked self-reported. \"Update now\" in ⚙ → Advanced → Models fetches again.

Results: every project has an output/ folder for its final deliverables (working files go elsewhere). When a run finishes, a Results card above the columns lists the files in output/ with Open and Show in Finder. When a run finishes, a talk-only model writes output/Project report.md (also under Made in Notes): the whole project in one page; \"Rewrite\" (or \"Write now\") next to it in the Results card writes it again.

Voice typing: the round mic next to Send (in the What box, the lead's chat and every agent column) turns speech into text. Click (or press Control+M while typing in a box), talk, then click or Control+M again; the words land in the box to edit and send (Esc cancels). It only transcribes: agents don't hear the owner or speak back. It uses Whisper, OpenAI's open-source speech model, running on this Mac: private, free, no AI plan usage, 99 languages detected automatically. The first click offers a one-time ~870 MB download. If it hears nothing, allow Exarca Agents in System Settings > Privacy & Security > Microphone.

Menus and keys: Settings (⌘,), Show/Hide Sidebar (⌘S), Fill Screen (⌃⌘F), Zoom In (⌘+), Zoom Out (⌘−), Actual Size (⌘0), Team (⌘1), Notes (⌘2). The Help menu has a Quick Guide (readable without a project or an AI) and the Keyboard Shortcuts (⌘/).

Runs: \"Start run\" begins; \"Stop run\" pauses everyone. \"Carry on\" in its place means a run is going but nobody is working: press it to get the lead moving again. A run also pauses by itself when a plan it uses passes 90% of a limit (⚙ → Advanced, Pause near a plan limit, on by default); press Start run to carry on. Agents cut off by an app restart carry on by themselves. The usage pill shows how much of each plan's limit is used.";

/// Comes before the guide, so the lead only answers.
const ANSWERING: &str = "\
The owner asked about the app. Answer in your chat, in plain language and briefly: what they see, what a card means, what to do next. \
Name the button to press when something needs doing. Use only what is below; if it isn't there, say you don't know, and for a problem mention Help > Something Not Working?. Call it \"the app\", \
except where macOS lists it by its full name. Only answer: don't save a What, split work, message agents, change files or finish the run \
because of this question.";

impl Hub {
    /// A read-only summary of a project, given with the guide.
    pub fn project_summary(&self, project_id: Id) -> Result<String> {
        let p = self.project(project_id)?;
        let team = self.list_agents(project_id)?;
        let s = &p.settings;
        let run = if s.run_active {
            "going"
        } else if s.run_finished {
            "finished"
        } else if team.iter().any(|a| a.config.role.id == crate::roles::WORKER) {
            "stopped or paused (Start run carries on)"
        } else {
            "not going"
        };
        let mut out = format!(
            "Project: {}\nFolder: {}\nWhat: {}\nRun: {}\nShow me the plan first: {}\nStop an AI after: {} messages\n",
            p.name,
            p.folder,
            if s.goal.trim().is_empty() { "(not written yet)" } else { s.goal.trim() },
            run,
            if s.approve_split { "on" } else { "off" },
            s.turn_limit
        );
        if !s.done_criteria.is_empty() {
            out.push_str("Success checklist:\n");
            for d in &s.done_criteria {
                out.push_str(&format!("- {}{}\n", d.text, if d.checked { " (met)" } else { "" }));
            }
        }
        out.push_str(if s.sandbox { "Wall (macOS sandbox): on\n" } else { "Wall (macOS sandbox): OFF, agents can reach the rest of the Mac\n" });
        if !s.read_only.is_empty() {
            out.push_str(&format!("Readable but never changed: {}\n", s.read_only.join(", ")));
        }
        if !s.can_change.is_empty() {
            out.push_str(&format!("Outside folders agents may also change: {}\n", s.can_change.join(", ")));
        }
        if let Ok(files) = self.deliverables(project_id) {
            if !files.is_empty() {
                out.push_str(&format!("Results (files the team delivered, inside {}; also in the Results card):\n", p.folder));
                for f in files {
                    out.push_str(&format!("- {} ({:.1} MB)\n", f.path, f.bytes as f64 / 1_000_000.0));
                }
            }
        }
        out.push_str("Team (the lead splits the work; each agent does one part and reports only to the lead):\n");
        let msgs = self.list_messages(project_id, 400).unwrap_or_default();
        for a in &team {
            let what = if crate::roles::is_lead(a) { "lead".to_owned() } else { a.config.part.clone().unwrap_or_else(|| a.config.role.name.clone()) };
            let mut n = format!("- {}: {what}", a.name);
            if let Some(why) = &a.config.why {
                n.push_str(&format!(" (why: {})", why.chars().take(160).collect::<String>()));
            }
            if self.is_busy(a.id) {
                n.push_str(", working now");
            }
            let last_system = msgs.iter().rev().find(|m| m.agent_id == Some(a.id) && matches!(m.kind, MessageKind::System));
            if last_system.is_some_and(|m| m.text.starts_with(crate::sandbox::NOT_WALLED)) {
                n.push_str(", STOPPED FOR SAFETY (macOS didn't confirm the wall; Retry is on its card)");
            }
            out.push_str(&n);
            out.push('\n');
        }
        let cards: Vec<String> = self
            .pending
            .lock()
            .unwrap()
            .values()
            .filter(|(_, m)| m.project_id == project_id)
            .map(|(_, m)| format!("- {}", m.text.chars().take(300).collect::<String>()))
            .collect();
        out.push_str(&format!("Cards waiting for the owner: {}\n", cards.len()));
        for c in cards.iter().take(8) {
            out.push_str(c);
            out.push('\n');
        }
        let feed: Vec<String> = msgs
            .iter()
            .filter(|m| matches!(m.kind, MessageKind::Board))
            .rev()
            .take(12)
            .map(|m| format!("- {}", m.text.replace('\n', " ").chars().take(240).collect::<String>()))
            .collect();
        if !feed.is_empty() {
            out.push_str("Recent status lines (newest first):\n");
            out.push_str(&feed.join("\n"));
            out.push('\n');
        }
        Ok(out)
    }

    /// What the lead gets from `app_guide`: the guide, and the project as it
    /// is right now. When it answers your message, or no run is going, it
    /// can't start or change a run until its turn ends (see `bus_call`).
    pub(crate) fn app_guide(&self, lead: &Agent) -> Result<String> {
        if self.in_chat(lead.id) || !self.project(lead.project_id)?.settings.run_active {
            self.guide_turns.lock().unwrap().insert(lead.id);
        }
        Ok(format!(
            "{ANSWERING}\n\n[How the app works]\n{GUIDE}\n\n[This project, right now]\n{}\n[Recent errors, newest first; some may be fixed since]\n{}",
            self.project_summary(lead.project_id)?,
            self.recent_errors(Some(lead.project_id))
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn summary_shows_the_lead_and_the_what() -> Result<()> {
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&d)?;
        let p = hub.create_project("Demo".into(), d.display().to_string())?;
        let hub2 = hub.clone();
        hub2.sync_lead(p.id).await?;
        let s = hub.project_summary(p.id)?;
        assert!(s.contains("What: (not written yet)") && s.contains(": lead") && s.contains("Show me the plan first: on"));
        assert!(s.contains("Cards waiting for the owner: 0"));
        Ok(())
    }

    #[test]
    fn the_guide_names_nothing_that_is_gone() {
        assert!(!GUIDE.contains("Obsidian") && !GUIDE.contains("Help chat"));
    }
}
