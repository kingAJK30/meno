# 0011: Endless first, progressive disclosure

Status: accepted.

Meno's two front ends showed how it works inside instead of just being easy to use: fifteen hotkeys in a footer that was cut off, keys that differ only by case (`d` deletes a question, `D` the whole deck), messages that named the quality gate, the verifier and config keys, twenty-four settings in one list, and three study modes presented as equals.

## Decisions

- **One way in: Study, which is Endless.** `Enter` on a deck (the *Study* button on the web) starts an Endless session. Flashcards and Test remain, one step away (deck screen; *More options* on the web). Older hotkeys still work but are no longer advertised.
- **Short footers, fuller help.** A footer shows at most a handful of actions for the current screen; `?` lists the rest.
- **Basic and advanced settings.** `Setting::advanced` marks the ones most people never touch; both front ends fold them away. Labels and help are plain language and the ones that are stored in different units are shown in the person's (seconds, not milliseconds). Changes apply and save at once; there is no separate save step.
- **Plain-language errors.** `meno_core::friendly` turns failures into one sentence each ("Can't reach your AI model", "Your API key was rejected"). Raw detail goes to stderr or a log, never the screen. The connection test says "Connected ✓" or what is wrong, and does not list models.
- **Check the model up front.** Both front ends test the connection at startup and show a one-line banner on the library if it fails. Nothing is blocked.
- **Notes feed questions.** Adding notes to an existing deck queues question writing (the first batch for an empty deck, the usual batch otherwise).
- **Cards can be edited.** `Store::update_item` changes a question in place; its study history is kept unless the answer changed. The editor uses the deck-file text format for a single question, so the rules are exactly the file format's.
- **Confidence prompt off by default.** It only applies to tests.

## Not done

The planned action-menu widget (Tab to a visible menu of actions) and the deck screen's menu-based layout were not built; hotkeys plus the library's action line and `?` help carry the discoverability for now. The reasoning-effort setting is still free text rather than a picker, and web form fields are still named by position rather than by stable key.

## Addendum: the footer is one line

The "short footers" decision had drifted: the deck footer listed fifteen keys and wrapped onto three lines. A footer is now a single unwrapped line of at most about 66 characters, the few actions a person reaches for first plus `? more`. A key table marks which bindings are shown with their `shown` text (empty means bound but not in the footer), so the footer and the handlers still come from one place, and a test fails if any screen's footer grows past the limit. Keys typed into an answer cannot use `?`, so the answering footer lists only what it needs.
