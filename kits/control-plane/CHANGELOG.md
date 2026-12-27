# Changelog

## 0.3.1

- **The writer names its input the control plane's message.** `control-plane-writer` called the `harness::send`
  message that starts its turn a wake; it now says message, and calls the functions it reads functions, not tools.
  Its rules are unchanged.

## 0.3.0

- **The project controller.** A new `control-plane-controller` profile for the control plane's chat. It reads the control plane and the board and acts for the person, preferring the board (To do starts a card's run), and confirms every write or side effect with one question first. That confirmation is the profile's rule: the engine holds only the calls the repository's permission file sends for approval, and refuses planning (releases, projects, deleting cards) to agents. Its sessions may call any function the engine allows an agent. Needs control-plane 0.0.2 or later.

## 0.2.0

- **The control plane writer.** The `control-plane-writer` profile writes the summary box (what happened, what is happening, what is left), the diary, notes on live runs and PR wait reasons, and checks every Needs you candidate with a recommendation, all with references.
