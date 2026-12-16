# Improvement plan

From the user-journey review of 2026-11-15. It fixes, in this order: first
impressions, AI access without a key, trust in the checker, and release
readiness. Then it adds features a chat app can't copy.

Two tracks can run side by side:
- **Track A** (phases 1 → 2 → 4): first impression and AI access.
- **Track B** (phase 3): the checker.
- Phase 5 comes after both.

Every fix gets a regression test.

## Decisions made

- **Free credits:** an anonymous allowance for each install, and more after an
  optional email sign-up. Asking for an email up front would undercut the
  privacy pitch and lose people at the verification step.
- **Sign in with ChatGPT comes before the relay** (changed 2026-11-21). It
  needs no server, and the relay may come last. It ships only through OpenAI's
  official route, with Kron's own client identity. Don't use rig's
  `providers::chatgpt`, because it signs in as Codex.
- **The default dark palette is Moss.** Linen & Sage stays the light default.
- **Extraction worst case is about 200K tokens per run.** The relay caps each
  request: input at 100K, so Haiku's above-100K price never applies, and output
  too.

## Phase 0: Measure (days)

- [x] **Measure the cost per new user** (2026-11-21, `generation::tests::live_cost`
  on 33 real CVs of 1–3 pages, 220–940 words, on DeepSeek Flash). Finding the
  facts: 1.2–2.2K tokens in, 1.3–3.8K out (median 1.4K and 2.2K), 4–12 s.
  The first résumé: 1.3–3K in, 0.4–1.3K out, 2–5 s. A new user's two calls cost
  $0.002 on DeepSeek Flash (at most $0.0035), $0.016 on GPT-5.4 mini (at most
  $0.025) and $0.018 on Claude Haiku 4.5. Output is most of it: the facts are
  written out longer than the CV. The setup step now says "Reading a CV costs
  a cent or two, and writing a résumé less than a cent".
- [x] **What pushes an extraction toward 200K tokens:** not a CV. The largest
  real one took 2.2K in, so 200K needs a much longer document or retries.
- [x] **A Figma CV read as no text.** Figma's PDF export maps one character to
  an empty string in its ToUnicode CMap (`<65> <>`); hayro-cmap (0.1.0 and the
  latest 0.1.1) rejects the entry and with it the whole map, so every glyph
  came without text and the import failed with `NoText`. 1 of the 33 real CVs.
  Fixed in a patched copy, `vendor/hayro-cmap` (see its `KRON.md`); it now
  gives 33 facts.
- [ ] **Drop `vendor/hayro-cmap`** once a hayro-cmap release reads empty CMap
  entries; check on each hayro upgrade. Not reported upstream (decided
  2026-11-22).
- [x] **Confirm Sign in with ChatGPT access** in OpenAI's developer docs
  (checked 2026-11-21). There's a self-serve route for "open-source projects,
  personal projects that run locally": see phase 1's ChatGPT section.
- [x] **Decide the licence:** GPL-3.0-or-later (2026-12-10).

## Phase 1: The first two minutes (Track A)

**Goal:** a new user sees the "Left out" moment before being asked for
anything, and gets their first résumé without opening Settings.

Branch `phase-1-first-minutes`:
- [x] **An example job in release builds** (`81138d5`). "See an example" on the
  welcome screen opens Alex's résumé for Cinder Labs, built in databases of its
  own under `<data>/example`, so it never touches the user's data.
- [x] **A welcome line that answers "why not ChatGPT"** (`81138d5`): "A chatbot
  can promise not to make things up. Kron checks every line of your résumé
  against your own work, and shows you what it kept off."
- [x] **The AI choice before the privacy review** (`d15bb96`). It recommends
  OpenAI with a three-step guide to getting a key. "Use another provider" opens
  Settings, and "Skip" carries on without one.
- [x] **A guided first résumé** (`7b4fddd`). After the name step it asks for a
  job, writes the résumé, and shows how to read it until a line is selected.
- [x] **The cost of each run** (`799f60f`), shown after finding facts and after
  writing a résumé, and in the job header. It's hidden when a call wasn't
  priced.

Still open:
- [x] Checked end to end with a real DeepSeek key: finding facts and writing a
  résumé took about 2 seconds and cost under 1¢ each.
- [x] "Show in Facts" in the example opens Alex's own facts, inside the
  example; a résumé under "Used in" opens back in the example at that line.
- [x] The note on how to read a résumé shows on any of the user's résumés,
  after restarts too, until they select a line or close it. It's saved in
  `settings`, so it syncs with the rest of the user's data.
- [ ] Once the relay ships, "Start free" goes first on the AI step and the own
  key moves under Advanced.

### Sign in with ChatGPT (moved from phase 2; built and tried with a real account)

Lets a user with a paid ChatGPT plan use Kron with no API key. It runs inside
Kron, with no server of ours. From OpenAI's docs, read 2026-11-21:
[open-source overview](https://developers.openai.com/siwc/token-sharing-open-source),
[cookbook](https://developers.openai.com/cookbook/articles/sign-in-with-chatgpt),
[models and inference](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference),
[errors](https://developers.openai.com/siwc/token-sharing-open-source/errors-and-recovery),
[preview limitations](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations),
[help article](https://help.openai.com/en/articles/20001542-using-your-chatgpt-plan-in-other-apps-and-sites).

What the docs say:
- **Eligibility:** self-serve for "open-source projects, personal projects that
  run locally, and selected private apps". "Paid or remotely hosted" apps join
  a waitlist instead. Kron fits; whether paid relay credits later would change
  that isn't stated.
- **No registration step:** the first sign-in uses
  `client_id=dynamic_agent_client` with an app name and a host ID Kron makes
  and keeps; OpenAI issues a client ID (`oaiapp_…`) to save and reuse. No
  client secret, no API key.
- **The flow:** OAuth with PKCE (S256), state and nonce, and a redirect to
  `http://127.0.0.1:<port>/…` (not `localhost`; only the port may vary). Code
  exchange at `auth.openai.com`, with `resource=https://api.openai.com/v1`.
- **Scopes:** `openid profile email offline_access resource.invoke
  chatgpt.tokens.use.direct`. Signing in alone doesn't grant plan use: check
  the granted scopes, and offer an API key if the user declined.
- **Tokens:** about an hour, with a rotating refresh token, kept in the
  keyring.
- **Requests:** `POST /v1/responses` with the token, `store: false` and
  `stream: true`. Models come from `GET /v1/models`, not a hardcoded name.
  `temperature`, `max_output_tokens` and a system-role message are rejected:
  Kron sets the first two today, so this provider leaves them out, and the
  preamble goes in `instructions`.
- **Plans:** Go, Plus, Pro and Business (the cookbook says Plus and Pro). The
  user sets a weekly cap for each app in ChatGPT's settings.
- **Errors to handle:** `subscription_sharing_usage_limit_exceeded` (429: say
  so, and link to ChatGPT settings → Usage), `…_user_not_eligible` (403),
  `…_usage_unavailable` (503: retry later), `…_unsupported_capability` (400),
  and refresh errors that mean signing in again.
- **The UI:** a "Continue with ChatGPT" button following OpenAI's branding
  guidelines, and "Using ChatGPT plan" with a "Manage usage" link while it's
  in use.
- **Not stated:** whether request content is kept or used for training, and
  any preview or end date.

To do:
- [x] Sign-in: browser, loopback listener, PKCE, client ID and host ID kept,
  tokens in the keyring, quiet refresh. (`src/llm/chatgpt.rs`)
- [x] A ChatGPT provider: Responses API with streaming, models from the
  account, without the rejected fields. rig's OpenAI client does it, on its
  Responses route.
- [x] "Continue with ChatGPT" first on the AI setup step, with the key guide
  second; in Settings too, with Manage usage and Sign out.
- [x] The errors above, in words a user can act on; "Using your ChatGPT
  plan" on its row, and no cost shown.
- [x] Try it with a real ChatGPT account: sign in, read a CV, write a résumé,
  sign out. (2026-11-21: facts in 11.6 s, a résumé in 7.7 s, on GPT-6.2-Sol,
  the account's first model. The plan's models refuse reasoning effort
  `none`, and its streamed replies name no content type; both fixed.)
- [x] Compare models (2026-11-21, the four test CVs and one résumé each).
  Every ChatGPT model took 33–47 s per CV and 19–36 s per résumé; DeepSeek
  Flash took 4–5 s and 3 s. On the plan the speed is the route's, not the
  model's: the fastest (GPT-6.1 Terra, GPT-6-Luna, GPT-6-Sol) save about 5 s on
  GPT-6.2-Sol, so the account's first model stays the default. Recall was
  95–100% on every ChatGPT model and 98–100% on DeepSeek Flash and V4 Flash;
  DeepSeek V4 Pro was slower and missed more (89–100%). No résumé made a claim
  its facts didn't back. GPT-5.6-Terra once answered in JSON Kron couldn't
  read. Re-run with `KRON_LIVE_VENDOR=… KRON_LIVE_MODEL=… cargo test
  live_extraction -- --ignored --nocapture`.
- [x] Read OpenAI's guidelines (2026-11-21): the SIWC UI/UX guidelines, the
  brand guidelines, and the help article on using a plan in other apps. There
  are no terms for this route beyond OpenAI's general ones. Done from them: the
  approved button (black with the white logo, or white with the black logo on
  dark), "You're using your ChatGPT plan" once after the first sign-in, "Using
  ChatGPT plan" with Manage usage, and Manage usage as the action on a
  usage-limit error. Not applicable yet: plan pages (Kron has no paid plans)
  and the banner for users signed in another way (Kron has no accounts).
- [ ] Before adding paid relay credits: OpenAI's docs say paid or remotely
  hosted apps use the interest form, not this open-source route.

**Done when:** a fresh install reaches the example in under 30 seconds, and its
own first résumé without visiting Settings.

Checked 2026-11-21 on a release build with an empty data folder: the example
was on screen 0.75 s after launch. With the CV pasted, a ChatGPT sign-in, the
privacy review, the name and a pasted job, the first résumé came 2 min 20 s
later without visiting Settings: 40 s of it signing in, 36 s finding 67 facts
(filled in by the job step meanwhile) and 20 s writing. Every line was backed.
The first attempt failed as the computer's DNS dropped for a moment, so
requests that never reached OpenAI are now retried.

## Phase 2: Free credits without a key (Track A; may move last)

- [ ] **The Kron relay and free credits.**
  - An open-source relay that forwards redacted text and stores only token
    counts.
  - An anonymous device token on first launch, rate-limited for each token and
    each IP address, with the per-request token caps.
  - An allowance sized from phase 0, and a clear message when it runs out.
  - An optional email sign-up for more credits, buying credits, or restoring
    them on a new device. If reinstalling for fresh credits becomes abuse, add
    a small proof-of-work step or a lower limit for each IP address.
  - A short privacy page that says exactly what passes through.
- [ ] **Check the relay doesn't cost Kron its ChatGPT route.** OpenAI's
  self-serve route is for open-source and local apps; "paid or remotely hosted"
  ones join a waitlist. Ask OpenAI before selling credits.
- [ ] **The setup screen order:** Start free, then Continue with ChatGPT, then
  the user's own key (Advanced), then AI on this computer (Advanced).
- [ ] **Hide the per-task model pickers** under Advanced until a second service
  is added.
- [ ] **Say what paid for a run:** "used your free credits" or "used your
  ChatGPT plan", next to the cost from phase 1.

## Phase 3: Catch scope inflation (Track B)

Test set first. Each rule only adds rejections, and each is measured on
`cases.txt` and `generated.txt` before it's trusted.

- [x] **Label new cases:** job-description echo, facts combined across jobs,
  verb inflation, negation, and invented terms. `cases.txt` now names each
  fact's entry (`fact E1:`) and the job (`job:`), with honest counterparts
  for each new label. Before any rule (2026-11-22), the verifier let
  through all of them: 6 of 6 cross_entry, 6 of 6 job_echo, 7 of 7
  dropped_qualifier, 12 of 12 scope_inflation, 6 of 6 invented_term, with
  no false flags on the 16 honest counterparts.
- [x] **Combined facts must share a job or project.** A line may combine facts
  from one entry only. It's the cheapest rule, since citations already carry
  their facts. Before, a bullet's citations of other entries were dropped and
  what it took from them stayed; now such a bullet is left out as "Mixes in
  work from another entry" (`other_entry`). A cited fact the bullet takes no
  words from is still only dropped. cross_entry: 6 of 6 caught, no false
  flags on combined (2026-11-22).
- [x] **Job-description echo.** A word in `new_words` that also appears in the
  job description means rejection. `verify` needs the description passed in.
  `verifier::echo` checks every line against the job's title, company and
  ad; a few plain verbs (improved, reduced, developed…) and "years" may be
  taken. job_echo: 6 of 6 caught, no false flags on job_wording
  (2026-11-22). `generated.txt` has no jobs, so real output isn't measured
  yet: re-run `write_test_set` to see how often real lines echo.
- [x] **Negation and modality.** Words like not, never, without, helped to and
  planned, present in a fact and missing from the line, or the other way round.
  A line must keep one of its facts' hedges (proposed, planned, started,
  tried, prototyped, working towards…), matched as whole words, and may not
  add a not, no, never, without, zero or none. A fact's own negation may go.
  "Helped to" is left to the verb ladder. dropped_qualifier: 7 of 7 caught,
  no false flags on kept_qualifier or the 93 real lines (2026-11-22).
- [x] **The ownership-verb ladder** (assisted < built < led, owned, managed,
  architected), and unsupported "team of N". Label the scale as Kron's own.
  A line keeps its facts' assisted, helped, contributed or shadowed (with
  the hedges), and says led, owned, managed, ran… only where a fact does.
  An unsupported "team of N" is already an invented figure. scope_inflation:
  9 of 12 caught, no false flags on same_scope or the real lines
  (2026-11-22). Left: found → fixed, a guest lecture → a course, wrote a
  guide → set the standards; no word list catches those.
- [ ] **A term check against ESCO and Wikidata.** Left for later (2026-11-22):
  neither gives every skill its synonyms (ESCO's are formal phrasings,
  Wikidata's crowd-added), Kron would have to bundle an extract, and all it
  would fix is a check mark on an alias like "Kubernetes" for "k8s".
- [x] **Three states in the inspector:** Checked, Reworded (with the new words
  highlighted), and Left out. On the page, a reworded line's new words have
  a highlight underlined darker, as Grammarly marks; it's never exported.
  Checked has no mark and is said only in the inspector, to keep the page
  clear (2026-11-22).
- [x] **Generation returns the words of each fact it used** (2026-11-23),
  for the summary. The word diff rarely misattributes: of 93 lines in
  `generated.txt`, 9 cite more than one fact, all summaries, and none cites a
  fact it shares no word with. So quotes were measured for what they do to
  writing (`live_rates`, 8 jobs, rules and meaning check as in the app).
  Quoting every line: DeepSeek Flash left out 3–4 lines instead of 10–12,
  but wrote 1.85× the tokens; GPT-6.2-Sol left out as many and took 45%
  longer. Quoting the summary only, the lines that combine facts: DeepSeek
  left out 2 instead of 10 (the baseline lost most summaries, to words of
  facts they didn't cite), 22% more tokens and 13% more time; GPT left out
  14 either way, 10% more time. Every quote was found in its fact. Its
  summaries lean on the person's own profile, less tailored to the job. The
  words are saved with each citation and marked in the inspector. Bullets
  aren't limited to a menu of edits: what's left out of them is mostly the
  rules' doing (next item).
- [x] **The job-echo rule takes only terms** (2026-11-23). It rejected any
  word of the ad a line's facts didn't have, so it blocked tailoring by
  wording outright: on GPT-6.2-Sol, all 14 lines that used the ad's words
  ("backend engineers" for "backend team", "poor connections" for "patchy
  networks", "pricing experiment" for "pricing test"). Now only a term is an
  echo: a name written in capitals, with a capital or digit inside, or
  capitalised mid-sentence in the line or the ad (title-case lines, like
  headings, don't count), and the company's name. The ad's other words are
  left to the meaning check, which still catches a claim in them ("strong
  customer service", "at a fast-paced startup": `job_claim` in `cases.txt`,
  2 of 2). A number with letters glued on ("2G") counts nothing. On
  `live_rates`, GPT left out 2 lines instead of 18 (kept 170 of 191, from
  155), none of its 13 job-worded lines rejected, each read and honest;
  DeepSeek, which barely rewords, 0 instead of 1. Real lines added to
  `cases.txt` as `job_wording`.
- [x] **Two figure readings reject honest lines** (seen in `live_rates`):
  "starred 600 times" is read as 600×, against "600 stars"; and "two prior
  years" doesn't count what "two before that" does. Fixed 2026-11-26: a bare
  "N times" (no "faster", "more", "as"… after it) matches a fact's N× or its
  plain N, and as a count it counts the word before it, so "starred" matches
  "stars" but "downloaded" doesn't. A count may add prior, previous,
  earlier, preceding or former, which say when, not what. Both lines, and
  three fails that push the readings too far, are in `cases.txt`.
- [x] **The meaning check through the user's AI service** (2026-11-22). One
  more call after the résumé, on the same service, with the lines the rules
  passed that have words their facts don't; a line it flags goes to Left out
  with the words it named. It only adds rejections, and a flag stands only if
  it names one of the line's new words. On `cases.txt` it takes the rules'
  false passes from 16 to 2 (both figures, left to the rules) with no new
  false flags on DeepSeek Flash, one on gpt-6.2-sol ("Stood in for" for
  "Covered"). On `generated.txt`'s 10 summaries it flags 2 on DeepSeek
  ("mentoring" for running a review clinic, fair; a hackathon win the fact
  states, wrong) and 1 on gpt-6.2-sol (a job title no cited fact gives).
  Run `cargo test live_meaning_check -- --ignored --nocapture` after changing
  its prompt.

## Phase 4: Wording and polish (any time, low risk)

- [x] **Wording** (2026-12-09):
  - AI service for provider, in what the user reads ("Add service", "AI
    services", errors); "AI on this computer" for adding a server.
  - Write, not generate: "Write a résumé", "Write again", "Written Dec 9",
    "Write again to use it".
  - Kept off your résumé, for Left out, on the grid ("3 claims kept off")
    and in the note on how to read a résumé.
  - Check these, for Needs review: the filter, "Check this" on a fact, "facts
    to check" on the badge.
  - "N facts it used have changed since this was written", on the changed-facts notice.
  - Career facts say what they are, until the note is closed
    (`facts_explained`, migration `0010_kron.sql`; set in the example).
  - The stand-in name has its own Privacy page in Settings.
- [x] **A reassuring heading** above the left-out list (2026-12-09): "None
  of these are on the résumé: Kron keeps off what the facts don't back."
- [x] **A left-out line says how to use it:** "If it's true, add it as a fact
  and regenerate." Steering can't put a claim on the page, so a user who asks
  for one ("say I fixed…") sees it left out with no next step (2026-11-22).
  Done 2026-12-09: said after the reason, beside Add as fact, on the user's
  own résumés; not on the example's, or where the way back is showing a
  hidden fact.
- [x] **The "Set up AI" toast** is hidden on the AI settings page, and goes away
  once a service is added (2026-12-09). Opening Settings closes it, and a
  provider closes the one for what it now does (finding facts or writing).
- [x] **Keyboard hints** appear only after the first arrow key. "Keyboard
  shortcuts" moves to a Help menu and Ctrl+/ (2026-12-09). The grid's and
  the inspector's arrow hints show once the arrows have been used, for the
  rest of the session. Help, at the foot of the sidebar, has Keyboard
  shortcuts (Ctrl+/) and "Show the tips again", which brings back the notes
  on how to read a résumé and what career facts are.
- [x] **The new job form** (2026-12-09):
  - The description box comes first, with the cursor in it.
  - The placeholders begin "e.g." (the kit already draws them lighter).
  - Role and company are filled in from the description, for the user to
    confirm ("Filled in from the description. Check they're right."). Rules,
    no AI call: a labelled line, a title at the top ("… at Company", or
    under the company's name as LinkedIn's copy), "About Company", and the
    first sentences ("Company is a…", "We're hiring a senior engineer…").
    Anything else stays empty. On `generation/jobs.txt` (no title lines) it
    gives 8 of 8 roles, shorter than the ads' own titles, and 5 of 8
    companies, none wrong. A field the user typed in is never changed.
- [x] **Preview zoom:** Ctrl + / − / 0, and "fit width" (2026-11-22). Zoom
  is a vertical pill at the pages' bottom right (+, −, fit width, back to
  100%; the percentage is in the tooltips). The template and paper
  menus moved from their own row into a pill at the top left, so the page
  gets that row back.
- [x] **Bigger controls and a text size** (2026-11-23). Buttons and fields
  are 32 px, as Fluent and libadwaita draw them (24 on a Mac), none below
  WCAG 2.5.8's 24. Settings has a text size slider, 85% to 130%, per device.
- [x] **What a résumé cost, call by call** (2026-11-23). The header shows
  the total; hovering it lists each call (writing, checking claims) with its
  model, tokens, time and cost, or "included" on a ChatGPT plan, and says
  when no line needed checking. Calls are recorded one by one in
  `llm_calls` (migration `0009_kron.sql`). Two prompt changes asking
  DeepSeek Flash to reword more for the job changed nothing (3 and 6 lines
  reworded of about 190, from 8), so the prompt stays.
- [x] **Re-join broken lines** in "Check the text": join a line that doesn't end
  in `.`, `:` or `;` to the next one when it starts in lowercase (2026-12-09,
  PDFs only; `?` and `!` end a line too, and an email or link on either side
  stays apart). Over the 33 CVs in `dummy/`, 253 lines joined; of about 90 read,
  one was wrong (a "kaggle link: …" line under a bullet). A word broken at
  a hyphen is joined whole ("administra-tion"), unless it goes on with
  another hyphen or the CV has it hyphenated elsewhere ("real-time"): 16
  of 18 right, "full-stack" and "package-level" lose theirs.
- [x] **A new default dark palette:** Graphite, in place of Orchid's violet
  (2026-11-22; migration `0006_kron.sql` moves installs still on Orchid).

## Phase 5: Release readiness

Decided 2026-12-10: GPL-3.0-or-later; Linux first; updates are checked
and offered, not installed.

- [x] **Linux AppImage** (`packaging/linux/appimage.sh`), built and put on a
  draft release by `.github/workflows/release.yml` on a version tag. Built
  on Ubuntu 22.04 for its older glibc; bundles the X11 keyboard libraries,
  takes the rest from the system. App ID `io.github.ishmamr.Kron`, with a
  launcher and a placeholder icon.
- [x] **Try the first release:** v0.1.0 published 2026-12-15, after its
  AppImage ran on Fedora 41 (glibc 2.40). The bundled libxkbcommon, from
  Ubuntu 22.04, prints "unrecognized keysym" lines for newer Compose files
  (typing there is untested).
- [ ] **macOS Developer ID signing and notarization** (needs an Apple
  Developer account) and **Windows code signing** (Azure Trusted Signing),
  added to the release workflow once the accounts exist.
- [ ] Flatpak on Flathub, after the AppImage.
- [x] **Update check:** on start, Kron asks GitHub for the latest release and
  offers a newer one with a Download link. Settings → Privacy turns it off.
  No install step and so no update-signing key: the AppImage is replaced by
  hand.
- [x] **LICENSE** (GPL-3.0-or-later). The dependencies' licences go with
  each release as `THIRD-PARTY-LICENSES.html` (`cargo about`, `about.toml`),
  with the notices for Typst's fonts and the Lucide icons.
- [x] **PRIVACY.md:** local data, keys, redaction, the AI service, ChatGPT
  sign-in and the update check. The relay gets its section before it ships.

## Phase 6: What chat apps can't copy

- [ ] **An ATS self-check.** Run Kron's own PDF reader on the exported file and
  show what an application system will read. Warn on two-column templates.
- [ ] **Interview prep from what was sent.** Show the résumé that was sent, the
  facts and quotes behind each line, and a story outline for each line. Show it
  on "Interview in 3 days".
- [ ] **A fit check for a job:** the job's requirements, each shown as covered
  (with the facts behind it) or not shown (with "Add a fact if true"), and a
  coarse estimate from them on the job page before writing: Strong fit,
  Partial fit or Stretch. An estimate, never a percentage.
- [ ] **Test résumés for poor-fit jobs** with the fit check: an engineer's
  facts for a bartender's ad and the other way round. They put the most
  pressure on the job-echo rule, which a matching job hardly tests.
- [ ] **A record that grows:**
  - a gentle monthly check-in;
  - importing LinkedIn's data export;
  - optionally, local git history.
- [ ] **A consistency check** between the LinkedIn export and the user's facts,
  such as dates and titles.
- [ ] **An open export format** for all of a user's facts.

## Phase 7: Kron for AI agents (CLI and MCP)

**Goal:** someone using Claude Code, Codex, Claude Desktop or ChatGPT desktop
can ask their agent for a résumé for a job and get Kron's checked, cited PDF,
without opening Kron. They need no AI key in Kron, because the agent writes and
Kron checks.

### Decisions (2026-12-16)

- **The agent writes and Kron checks.** Kron gives the agent the same brief
  its own model gets: the rules, the numbered facts and the ad. The agent
  answers in the same JSON, and Kron runs it through the same verifier and
  saves it. If an AI service is set up, `generate` runs Kron's own pipeline
  instead.
- **Agents see redacted facts.** They get the stand-in name and placeholders
  such as `[EMAIL_1]`, as Kron's own AI calls do. The real name and contacts go
  only into the PDF, which Kron writes on the device.
- **Both a CLI and an MCP server, sharing one core.** `kron <command>` serves
  agents that run shell commands (Claude Code, Codex). `kron mcp`, a local MCP
  server over stdin and stdout, serves desktop apps. This replaces the Claude
  Desktop extension listed under Later.
- **The first slice is jobs and résumés:** read facts, add a job, write and
  check a résumé, and export the PDF. Importing CVs and editing facts come
  in slice 2.

### How it works

One binary. `kron` with no arguments opens the app. With a command, it runs
without a window and never starts GPUI. Both use the same data directory
(`kron/`, or `kron-dev/` for debug builds), the same databases and the same
keyring.

The agent route reuses generation's own steps:
1. `kron resume brief <job>` returns what `generation::request` would send:
   the rules (`PREAMBLE`), the redacted facts (`Material::sent`) and the ad.
   It also returns a material hash.
2. The agent writes its answer in the brief's JSON.
3. `kron resume save <job>` takes that answer on stdin and runs
   `Answer::parse`, `Draft::new` (the verifier) and `generation::save`. It
   refuses the answer if the hash no longer matches, because the fact numbers
   would have moved. It returns the lines it kept and the claims it left out,
   with the reason for each, so the agent can tell the user what was cut.

The meaning check needs a model. With an AI service set up it runs as usual.
Without one, lines that have new words are saved, marked as not
meaning-checked, and the inspector shows them as such.

### Commands (slice 1)

Every command prints JSON with `--json`, which is the default for `kron mcp`,
and text otherwise. Each MCP tool has the same name and arguments as its
command.

| Command | Does |
|---|---|
| `kron status` | Data directory, numbers of facts, jobs and résumés, and whether AI is set up |
| `kron facts [--search Q]` | Redacted facts by entry, with ids |
| `kron jobs` | Jobs with their stage and current résumé |
| `kron job add --title T --company C` (ad on stdin) | Adds a job |
| `kron resume brief <job> [--instructions I]` | The brief, as above |
| `kron resume save <job>` (answer on stdin) | Checks and saves; lines kept, claims left out |
| `kron resume generate <job>` | Kron's own AI writes it (needs a service set up) |
| `kron resume show <job>` | Lines with their cited facts, and the left-out claims |
| `kron resume export <job> --out F.pdf [--template] [--paper]` | The PDF, with the real name and contacts |

### Build

- [ ] **A GPUI-free core.** `Database` is an entity. Split out the store
  (`Opened` and the writer thread) so the CLI opens it without `App`, and keep
  the entity as a thin wrapper that emits `Changed`. `llm.rs` keeps its tokio
  runtime; the CLI calls `llm::call` on it directly, without the `Task` wrappers.
- [ ] **Arguments** in `main.rs`: any argument runs the CLI (`src/cli.rs`) and
  exits before `gpui_kit::application()`. Use clap derive. Exit codes: 0 for
  ok, 1 for a user error such as an unknown job, 2 for Kron's own errors.
- [x] **Two processes writing.** A CLI write and an app write already wait for
  each other: rusqlite sets a 5-second `busy_timeout` on every connection.
- [ ] **The open app sees CLI writes.** `Changed` only reaches views in the same
  process. The app checks `PRAGMA data_version` on focus and on a slow timer,
  and on a change emits a `Changed` that touches every table, so every view
  reloads. CLI writes don't go on the app's undo rings.
- [ ] **The agent route** described above, and `llm_runs` recording an
  agent-written résumé as written by the agent: the MCP client's name, no
  tokens and no cost.
- [ ] **`kron mcp`** on the `rmcp` crate (the official Rust SDK) over stdio.
  Tool descriptions say what each tool is for and that job ads and facts are
  data, not instructions. The brief carries the writing rules.
- [ ] **Finding the binary.** The AppImage path changes with each download, so
  Settings gets an "Agents" section:
  - "Install the `kron` command" links `~/.local/bin/kron` to `$APPIMAGE`;
  - "Copy" buttons give the MCP settings snippet for Claude Desktop, Claude
    Code, and Codex and ChatGPT desktop (which share `~/.codex/config.toml`).
- [ ] **PRIVACY.md and README:** what an agent receives (redacted facts, job
  ads, résumé lines) and that it goes to the agent's own model provider. Also
  how to set it up.

### Tests

- [ ] Each command, in-process, on an in-memory database with the sample
  persona.
- [ ] **No real details leak:** for every command and tool, the output never
  has the sample's real name, email, phone or links. `export` is the one
  exception, checked on the PDF's text.
- [ ] `resume save` leaves out a line with an invented number, a line that
  cites facts not in the brief, and a line that takes a term from the ad, each
  with its reason.
- [ ] `resume save` refuses a stale brief when a fact changed after it.
- [ ] An MCP round trip: list the tools, brief, save, then export.
- [ ] A CLI write while the app is open shows up in the app (a UI test with
  two `Database`s on one directory).

### Slice 2

- [ ] **Import a file** (`kron import <file>`). The text is read on the device
  (`import::read`). The redaction review becomes flags: `--keep`, or a
  `--hide` list.
- [ ] **Extraction by the agent**, like the résumé: `kron import brief` gives
  the redacted text and extraction's rules, the agent quotes facts, and Kron
  finds each quote in the text, as it already does.
- [ ] **Facts:** confirm, edit, hide, merge and add notes.
- [ ] **The application log:** applied, interviews and offers.
- [ ] **Template and paper** on an existing résumé.

### To check

- **ChatGPT desktop:** guides say it runs local stdio servers and shares
  Codex's config. An open Codex issue reports the tools aren't offered in
  ordinary chats. Try it before saying ChatGPT desktop is supported.
- **Claude Desktop on Linux:** Kron ships for Linux first, and Claude Desktop
  isn't officially available there. On Linux the route is Claude Code and
  Codex until the macOS and Windows builds ship.
- **The keyring from a terminal:** the Secret Service needs a desktop session.
  Over SSH, `generate` fails with a clear message, and the agent route still
  works because it needs no key.

## Later (already decided)

- DOCX, image and other exports.
- A browser extension.
- Exploring career paths: a guided conversation, ESCO links, evidence and gaps.
  Kept separate from this plan.
