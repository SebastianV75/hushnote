# Hushnote design

Rules for building or changing anything people see in Hushnote. The values live in `src/ui.rs`: the palette is `P`, and `sans` and `mono` make the text styles. If this file and the code disagree, the code wins and this file gets fixed.

## Direction

**A quiet desk with paper on it.** The window is dark and nearly without color. What the person made, their sessions and notebooks, is the only thing that looks like paper: light sheets with their own words on them, inside folders.

Someone uses Hushnote while paying attention to something else, a class or a meeting. Later they come back for one answer: what was said, what was decided, what is due. So:

- **While recording, the window asks for nothing.** The time, the last phrase and Stop are in sight. Nothing opens, moves or takes the focus by itself.
- **Afterwards, the content comes first.** The transcript, the summary or the question is the largest thing in the panel. Controls sit around it, in grey.
- **It says what stays on this machine.** Wherever text could go to a service, the control that sends it says so, and names who gets it. The first time, the app asks before sending.

## What is Hushnote's own

Keep these. A screen that loses them could belong to any app.

- **Sheets and folders.** A session is a sheet: date, title and real lines from its notes. A notebook is a folder with its newest sheets sticking out, the ones behind slightly tilted. Never replace the lines with an icon or a grey placeholder, and never use paper for settings, notices or empty boxes.
- **The block wordmark**, "hush" in grey and "note" in white. Only on Home.
- **The transcript as a conversation.** You on the right in a bubble, Them on the left without one, with the time in the margin.
- **The capsule.** While recording with another window in front, a small bar at the top of the screen with a red dot, the time and the last phrase. It goes away while Hushnote has the focus, because the window already says all of it and the bar would cover the title. It takes no clicks. When a track has no audio it says so instead of the phrase; a muted microphone is said in yellow before it, because the others can still be heard.

A new screen starts by deciding what the main thing on it is, and whether it is paper (something the person made) or desk (a tool to work with it).

## Color

Only dark. Use the names in `P`, not new hex values.

| Name | Use |
|---|---|
| `window`, `panel`, `raised` | Behind the sidebar, the main panel, and what sits on it: fields, bubbles, the selected row |
| `well`, `code` | Code blocks and code inside a line |
| `line` | Borders, separators and the fill of buttons |
| `text`, `secondary` | What is read, and what goes with it |
| `dim` | Placeholders and marks that can be missed. Never the only place something is said |
| `accent` blue | Something is on, new or done: caret, selection, unseen dot, checked task, sound level. Not for buttons |
| `rec` red | Recording: its dot and the Stop square. Not for errors |
| `warn` yellow | Something needs attention: a dot and its message |

Paper has its own colors, in `paper()`: `#ECEAE4` in front, darker behind, with dark text.

Color never says something alone. A dot comes with text, a label or a message in the footer.

## Type

Geist for everything that is read. Geist Mono for what is measured or belongs to the file system: times, durations, dates on paper, counters and paths. Section labels (`MY NOTES`, `DUE SOON`) are mono in capitals, and they name a group, never sit on top of a title.

| Size | Use |
|---|---|
| 26 / 650 | Name of a notebook, on its cover |
| 19 / 600 | The question of a flashcard, first heading of a summary |
| 17 / 600 | Second heading, title of an empty view |
| 15 | Transcript, summary (26 line height) and notes (24) |
| 14–14.5 | Sidebar, buttons and chips |
| 12.5–13.5 | Secondary text, tabs and footer |
| 11.5 mono | Section labels |

Smaller text exists only on the sheets, as a preview.

## Layout

- The sidebar is 272 wide and has no background of its own. The main panel is bordered, 10 from the edges of the window, with a 56 header (taller when it needs a second line) and a 46 footer.
- What is read goes in a centered column of 720 at most (`COLUMN`). Home and notebook covers use 960 (`COLUMN_WIDE`), for their grids.
- One main action per view, with the red dot if it records. The rest are chips without a background.
- The footer holds the notes folder or the last message on the left, and facts about what is open on the right. Don't put actions there.
- Radius: 12 the panel, bubbles and composer; 13–14 folders and flashcards; 9 rows and buttons; 5–7 small controls. What is inside has a smaller radius than what holds it.
- Surfaces go up by color. Only sheets of paper have a shadow.
- A menu opens next to its button, and a question over a darkened window with the answer that changes nothing focused. Both are `raised` with a `line` border and close with Escape. When nobody asked for anything, as when a recording ends, the question goes in the view instead, so it doesn't interrupt.
- **The keyboard does what the mouse does.** Tab goes through every control in reading order, Enter and Space press it, and a blue ring inside its edge shows where the person is. The sessions in the sidebar are a single Tab stop, and the arrows move inside: with a year of classes, Tab would never get to the panel. Tab skips what does nothing now (`disabled`, at 0.45). When a control goes away, the page takes the focus, never the next control: a second Enter must not press what nobody chose. Menus and questions give it back to what opened them. If that control is gone, nothing has the focus and Tab starts from the top.
- **Ctrl+R records, and Ctrl+R stops.** It presses the button of the view that has the red dot, or New session where there is none, and that button's tooltip says so. It stops from any view. Held down it counts once, and it does nothing with a question or a menu open or while the last phrase is being written. When a recording starts, by key or by mouse, the cursor goes to the notes: it is the only time that the focus moves on its own, because the person has just asked to record.
- Almost nothing moves: hover and the sound levels. Motion has to explain where something went.

It has to work at 860x560, the smallest window. When space runs out, first drop dates and durations, then move what goes with the title to a second line of the header (the subject and the views), then shorten labels. The title of the session and the main action stay: a long title takes two lines before it is cut.

## Words

Short sentences in English, in plain words. An empty view says what will appear there and gives the button that starts it. An error says what happened and what to do, in the place where the person was working. The sidebar and the footer cut long text, so the full message is always somewhere else too. Name the program that does the work ("Parakeet", "Claude") when it decides where the text goes.

## Before adding a piece

Look for it in `src/ui.rs` first: `nav_item`, `action_button` (with a mark), `plain_button` (without one), `chip_button`, `menu_chip` (opens a menu), `disabled_button` (says why it does nothing), `setup_row`, `task_row`, `flashcard`, `folder_card`, `session_sheet`, `column`. Every control has a `role`, a `label` and a `pressable`, which is `on_press` plus where the focus goes afterwards: with those three the keyboard reaches it.

## Avoid

- Identical cards in a row for things that are not sheets or folders.
- Gradients, glows, blurred glass, sparkles and robot pictures.
- Blue or red buttons, and icons that only decorate.
- Statistics nobody acts on.

## Known problems

Don't copy these into something new. Fixing one is its own change.

- `dim` has a contrast under 3:1 on the panel, and some hints and section labels use it.
- Buttons made with `action_button` and an empty mark ("Previous", "Ask") have their label off center. Use `plain_button`.

## Check it

Run `scripts/verify.sh scenes` and look at both sizes. A new view or state gets its own scene.
