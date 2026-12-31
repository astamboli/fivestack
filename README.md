# Fivestack

A standalone League of Legends draft helper and game review tool for a five-player team, written in Rust.
It runs on your computer, opens in its own window, and keeps your keys and games there.

## Start it

**Easiest:** download the zip for your computer from the [Releases page](https://github.com/astamboli/fivestack/releases), unzip it and open `fivestack`. Windows shows a SmartScreen warning the first time (More info, Run anyway). A Mac blocks it until you allow it under System Settings, Privacy & Security. `fivestack-mac.zip` is for M-series Macs.

**From source:**

1. Install Rust from https://rustup.rs. On Windows, say yes if it offers the Visual Studio build tools.
2. Windows: double-click `run.bat`. Mac: run `./run.command` in Terminal. The first start builds the app, which takes a few minutes.
3. To look around first, use `demo.bat` (or `./run.command --demo`). It uses made-up players and a looping draft, and needs no keys.

## Share it with your team

**The app.** Put this folder in a GitHub repository, then push a tag:

```
git tag v0.2.0
git push origin v0.2.0
```

GitHub builds Windows and Mac versions and puts them on the repository's Releases page. Friends download, unzip and open it, with no Rust needed. The app isn't signed, so the first time Windows shows a SmartScreen warning (More info, Run anyway) and a Mac blocks it until you allow it under System Settings, Privacy & Security.

**The data.** One person syncs, then uses Save team file on the Team page and sends the file. Everyone else uses Import team file. It holds the roster, champion ratings, games, meta and pro drafts, and never your API keys. Importing again later adds what's new.

## Set it up

1. **Settings:** paste a Riot API key from https://developer.riotgames.com and pick your server. The basic key stops working after 24 hours. Register a personal key there to avoid replacing it daily.
2. **Team:** add your five players as Name#TAG with their roles, then choose Save and sync games.
3. **Meta:** choose Import from OP.GG after each patch. If that ever stops working, Sample games counts ranked games through Riot instead, at about 50 a minute with a basic key.
   **Team, Rate champions:** have each player mark their best, comfortable, learning and won't-play champions.
   **Pro (optional):** download recent top-league drafts from Leaguepedia.
4. **Video (optional):** install ffmpeg. Windows: `winget install Gyan.FFmpeg`. Mac: `brew install ffmpeg`. Restart Fivestack afterwards.
5. **Written coaching and video feedback (optional):** add a Claude API key in Settings. Usage is billed to that key. Each video moment sends up to 6 still frames.

## How suggestions are scored

Scores are in points, roughly percentage points of win chance. They are a guide for discussion, not a prediction, and have not been checked against real results.

- **Comfort:** the player's record on the champion, pulled towards their average when there are few games, with recent games counting more, plus practice, mastery, gold lead at 15 minutes, and what the player says about the champion. A player's own rating counts most when there are few games.
- **Meta:** win rate from OP.GG and any ranked games you sampled, pulled towards even when the sample is small.
- **Synergy and matchup:** how pairs do in the sample compared with what each champion does alone, plus a small set of known combos and rules.
- **Team fit:** engage, frontline, damage mix, sustained damage, waveclear and protection.

The champion traits behind team fit live in `src/champs.tsv` and are judgment calls. Edit that file and restart to change them. Champions missing from it get traits guessed from Riot's class tags.

## Limits

- OP.GG doesn't document its field names, so the importer works them out from the server's own descriptions. If it can't, it changes nothing and saves `opgg-sample.txt` in your data folder.
- Leaguepedia allows about one request a minute, so the pro download can pause.
- Riot's API usually leaves out custom games, so scrims may not appear in your history. You can still review them from video.
- Riot records positions once a minute, so "looks isolated" in a review is an estimate.
- When Riot hides names in champ select, Fivestack doesn't try to reveal them. Scouting only works for Riot IDs you type in.
- Replay files (.rofl) can't be opened. Record the replay as a video first.

## Riot's rules

The app only reads champ select and always offers several choices. It never picks, bans or hovers. The League client's local API isn't officially supported by Riot, so a client update can break the live draft. Riot asks that products be registered in its Developer Portal, including any use of the client API. Do that before sharing this beyond your team.

Fivestack isn't endorsed by Riot Games and doesn't reflect the views or opinions of Riot Games or anyone officially involved in producing or managing Riot Games properties. Riot Games and all associated properties are trademarks or registered trademarks of Riot Games, Inc.

## Files

`engine.rs` scores drafts and comps, `review.rs` reviews games, `video.rs` handles recordings, `lcu.rs` reads champ select, `riot.rs` talks to Riot, `opgg.rs` and `pro.rs` import OP.GG and Leaguepedia data, `ui/index.html` is the interface. Run `cargo test` to check everything.
Your data is in `%APPDATA%\Fivestack` on Windows and `~/Library/Application Support/Fivestack` on Mac.
