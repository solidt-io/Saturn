//! Local demo data for the same chat.get and chat.turns paths as connected sessions.
//! Commands here are transcript strings, never submitted to a process.

use serde_json::{Value, json};

pub fn transcript() -> Vec<Value> {
    let user = |id: &str, text: &str| json!({"kind":"user", "id":id, "text":text});
    let reply = |id: &str, text: &str| json!({"kind":"assistant", "id":id, "text":text});
    let tool = |id: &str, summary: &str, output: &str, error: bool| {
        json!({
            "kind":"tool", "id":id, "name":"exec_command", "summary":summary,
            "detail":summary, "output":output, "status": if error {"error"} else {"done"}
        })
    };
    vec![
        user(
            "wiki",
            "Få forberedet llm wiki og pr auto hvis man slår llm wiki til.",
        ),
        reply(
            "wiki-intro",
            "Jeg gennemgår projektindstillingerne, wikiens kø og den måde PR Auto følger ændringer i projektet på.",
        ),
        tool(
            "inspect-wiki",
            "rg -n 'wiki|pr_auto' crates packages/desktop/src",
            "crates/saturn-daemon/src/wiki.rs\npackages/desktop/src/components/Wiki.tsx",
            false,
        ),
        reply(
            "wiki-report",
            r#"**LLM Wiki og PR Auto**

Wikiens jobkø er knyttet til projektet. Man kan aktivere en wiki for ét projekt uden at slå den til på alle de andre. Når der oprettes en pull request, kan PR Auto sende en opgave til den samme kø.

**Ved opsætning**

- Gå til projektet og åbn indstillingerne for LLM Wiki.
- Vælg den mappe, hvor wikiens Markdown-filer skal ligge.
- Aktivér de begivenheder, der skal få agenten til at opdatere indholdet.
- Kontrollér at agenten kan læse den valgte mappe.

**Når der sker ændringer**

| Begivenhed | Opgave |
| --- | --- |
| Ny pull request | Find relevante sider |
| Opdateret gren | Læs de nye ændringer |
| Godkendt pull request | Afstem sidernes indhold |
| Lukket pull request | Afslut ventende arbejde |
| Manuel kørsel | Gennemgå hele projektet |

En manuel kørsel bruger samme indstillinger som den automatiske. Dermed kan man afprøve en ændring i opsætningen inden den første automatiske opdatering.

**Hvad sker der med de eksisterende sider?**

Siderne ligger fortsat i projektets wikimappe. Hvis du slår automatisk opdatering fra, kan du fortsætte med at læse og redigere dem selv.

**Kontrol**

- Projektindstillingerne kan gemmes og indlæses igen.
- Opgaver bliver lagt i kø på den rigtige maskine.
- En deaktiveret wiki opretter ingen nye kørsler.
- Flere ændringer i samme pull request kan behandles samlet.

Man kan følge køen i projektet. Hvis en kørsel stopper, ligger den sidste status sammen med opgaven, så man kan undersøge fejlen og starte en ny kørsel med de samme indstillinger.

Jeg har også lagt en kort beskrivelse af arbejdsgangen i dokumentationen."#,
        ),
        user(
            "settings",
            "Hvilken agent og model bliver brugt til wiki? Er MCP også opdateret?",
        ),
        reply(
            "settings-info",
            r#"**Agent og model**

Wikiopgaver bliver startet af den maskine, som har projektet åbent. De bruger projektets wikiindstillinger både ved manuelle kørsler og når der kommer en opdatering fra PR Auto.

| Indstilling | Bruges til |
| --- | --- |
| Agent | Starter den valgte CLI |
| Model | Vælger udbyderens model |
| Projekt | Afgrænser arbejdsområdet |
| Wiki | Finder siderne i projektet |
| PR Auto | Lægger opgaver i kø |

**Sådan starter en kørsel**

1. En ændring bliver registreret på projektet.
2. Jobbet bliver lagt i kø med projektets identitet.
3. Agenten læser den relevante del af wikien.
4. Nye oplysninger bliver skrevet til de berørte sider.
5. Resultatet bliver gemt på den afsluttede opgave.

**Indstillinger i Saturn**

I dag kan man åbne en samtale og vælge den ønskede agent og model. Man kan også angive et model-ID direkte, hvis modellen endnu ikke står på listen.

Wikiens opsætning er anderledes. Her kan du se, om automatiske kørsler er slået til, og følge den seneste opgave. Ved en manuel kørsel bruges det gemte valg fra projektet.

Når man bruger flere maskiner, kan den samme agent have forskellige modeller til rådighed. Derfor skal modellisten komme fra den maskine, der skal udføre arbejdet.

Der mangler en egentlig modelvælger i brugerfladen.

**MCP – nej, den er ikke fuldt opdateret endnu.**

| Funktion | Status |
| --- | --- |
| AGENTS.md og skills | ✅ |
| Opgavestyring | ✅ |
| Læse og søge i wikien via MCP | ❌ |
| Skrive observationer via MCP | ❌ |
| Styre wikibotten via MCP | ❌ |
| PR Auto via MCP | ❌ |

Jeg vil anbefale, at vi tilføjer en agent- og modelvælger med samme muligheder som resten af Saturn samt fuld MCP-understøttelse af LLM Wiki. Så kan alle agenter bruge wikien som fælles hukommelse."#,
        ),
        user(
            "picker",
            "øhm der skal være en modelvælger ligesom vi har ved chats.",
        ),
        reply(
            "inspect-picker",
            "Jeg undersøger hvor chats henter deres modelliste og kobler wikiens indstillinger på den samme vælger.",
        ),
        tool(
            "find-picker",
            "rg -n ModelPicker packages/desktop/src",
            "packages/desktop/src/components/Chat.tsx\npackages/desktop/src/components/ModelPicker.tsx",
            false,
        ),
        tool(
            "find-settings",
            "rg -n 'model|agent' crates/saturn-daemon/src/wiki.rs",
            "agent: Option<String>\nmodel: Option<String>",
            false,
        ),
        tool(
            "read-api",
            "cat packages/protocol/src/index.ts",
            "export type WikiSettings = { enabled: boolean }",
            false,
        ),
        tool(
            "edit-picker",
            "apply_patch",
            "Updated wiki settings and model picker.",
            false,
        ),
        tool(
            "check",
            "cargo check -p saturn-daemon",
            "Finished dev profile.",
            false,
        ),
        tool(
            "test",
            "cargo test -p saturn-daemon wiki",
            "test result: ok",
            false,
        ),
        tool(
            "typescript",
            "bun run typecheck",
            "Typecheck passed.",
            false,
        ),
        tool("build", "bun run build", "Build complete.", false),
        reply(
            "picker-done",
            r#"Nu har **LLM Wiki samme modelvælger som chats** under Indstillinger → Wiki.

- Vælg agent og model fra den søgbare liste.
- Angiv et brugerdefineret model-ID.
- Valget gemmes og bruges ved både manuelle og automatiske kørsler.

Build, typekontrol og begge relevante integrationstests består. Selve brugerfladen er endnu ikke visuelt testet."#,
        ),
        user("open-pr", "super du må gerne lave en PR på dette."),
        reply(
            "prepare-pr",
            "Jeg tjekker ændringerne og GitHub-repoet, før jeg laver et commit og åbner PR’en.",
        ),
        tool(
            "git-status",
            "git status -sb; git remote -v; git log -2 --oneline; git branch -r | head; which gh; git diff --stat",
            "## saturn/f-forberedet-llm-wiki-og\n8 files changed, 83 insertions(+), 9 deletions(-)",
            false,
        ),
        tool(
            "git-commit",
            "git log --oneline origin/main..HEAD | head; git add README.md crates/saturn-base/src/{config,protocol}.rs",
            "Changes staged for commit.",
            false,
        ),
        tool(
            "git-fetch",
            "git fetch origin main && git log --oneline origin/main..HEAD && git diff --stat origin/main..HEAD",
            "origin/main updated",
            false,
        ),
        tool(
            "git-rebase",
            "git rebase --onto origin/main c254a53 && git push --force-with-lease=refs/heads/saturn/f-forberedet-llm-wiki-og",
            "CONFLICT (content): crates/saturn-daemon/src/handlers.rs\nCONFLICT (content): crates/saturn-daemon/src/core.rs",
            true,
        ),
        tool(
            "git-conflict",
            "rg -n -C5 '<<<<<<<|=======|>>>>>>>' crates/saturn-daemon/src/{handlers,core}.rs | cut -c1-160",
            "crates/saturn-daemon/src/handlers.rs\ncrates/saturn-daemon/src/core.rs",
            false,
        ),
        reply(
            "resolve",
            "Den nyeste `main` har ændringer i både planlægningen og API’et. Jeg løser de to konflikter og tester igen, så PR’en kun indeholder wikiændringerne.",
        ),
        tool("fix", "apply_patch", "Both conflicts resolved.", false),
        tool(
            "git-add",
            "git add crates/saturn-daemon/src/{handlers,core}.rs",
            "Changes staged for commit.",
            false,
        ),
        tool(
            "git-continue",
            "git rebase --continue",
            "Successfully rebased.",
            false,
        ),
        tool(
            "git-check",
            "cargo test -p saturn-daemon wiki && bun run typecheck",
            "All checks passed.",
            false,
        ),
        tool(
            "git-push",
            "git push -u origin HEAD",
            "Branch published.",
            false,
        ),
        tool(
            "pr",
            "gh pr create",
            "https://github.com/solidt-io/Saturn/pull/30",
            false,
        ),
        reply(
            "pr-done",
            "PR oprettet: [#30 – LLM Wiki, modelvælger og PR Auto](https://github.com/solidt-io/Saturn/pull/30)\n\nBuild, typekontrol og begge relevante integrationstests består. PR’en er klar til review.",
        ),
    ]
}

pub fn sample_meta(method: &str) -> Option<Value> {
    let changes = |total, files: &[(&str, u64, u64)]| {
        let files = files
            .iter()
            .map(|(path, added, removed)| json!({"path":path,"added":added,"removed":removed}))
            .collect::<Vec<_>>();
        json!({"files":files, "total":total, "skipped":total - files.len()})
    };
    Some(match method {
        "chat.context" => json!({"used":23000, "limit":100000}),
        "chat.resume" => json!({"mode":"off"}),
        "chat.turns" => json!([
            {"id":"wiki-report", "ms":123000},
            {"id":"picker-done", "ms":84000, "changes":changes(8, &[
                ("README.md", 3, 0), ("crates/saturn-base/src/config.rs", 5, 0),
                ("crates/saturn-base/src/protocol.rs", 4, 1), ("crates/saturn-daemon/src/wiki.rs", 9, 2),
                ("crates/saturn-daemon/src/handlers.rs", 8, 1), ("packages/desktop/src/components/Wiki.tsx", 39, 3),
                ("packages/desktop/src/components/ModelPicker.tsx", 11, 2), ("packages/protocol/src/index.ts", 4, 0)
            ])},
            {"id":"pr-done", "ms":128000, "changes":changes(45, &[
                ("README.md", 32, 3), ("crates/saturn-base/src/protocol.rs", 511, 23),
                ("crates/saturn-daemon/src/handlers.rs", 1667, 74), ("crates/saturn-daemon/src/core.rs", 1386, 62),
                ("crates/saturn-daemon/src/wiki.rs", 2425, 52), ("packages/desktop/src/components/Wiki.tsx", 1547, 55),
                ("packages/desktop/src/styles.css", 726, 45), ("packages/protocol/src/index.ts", 606, 12)
            ])}
        ]),
        _ => return None,
    })
}
