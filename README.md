# mpris_widget

A lightweight MPRIS D-Bus controller and JSON metadata streamer for status bars and desktop widgets (such as Waybar or Eww).

## Features
- Native D-Bus communication via `zbus` (no external `playerctl` dependency required)
- Event-driven background daemon (`~6 MB` RAM, `0%` idle CPU) that streams live JSON updates when playback state, track metadata, active player, or queue changes
- Playback controls (`play`, `pause`, `play-pause`, `stop`, `next`, `previous`)
- Relative seeking (`seek`), absolute timestamp jumping (`position`), and playlist/queue track selection (`goto`)

## Usage

### 1. Start the Metadata Listener (Daemon Mode)
Run without an action to start listening and printing JSON objects to `stdout`:

```bash
mpris_widget
```

Optional flags:
- `--from-output-file`: Persist and restore the active player name across restarts
- `--clean-start`: Force a clean restart of the background socket listener

### 2. Control Playback
Send commands to the running daemon (automatically falls back to direct D-Bus calls if the daemon is not running):

```bash
# Basic playback controls (targets the active player, or specify one)
mpris_widget play-pause
mpris_widget play-pause vlc
mpris_widget next
mpris_widget previous
mpris_widget stop

# Switch the active player tracked by the daemon
mpris_widget select firefox

# Force a fresh D-Bus read and print of current metadata
mpris_widget refresh

# Seek forward or backward (in seconds)
mpris_widget seek 10
mpris_widget seek -5
mpris_widget seek vlc 15

# Jump to an exact timestamp (in seconds)
mpris_widget position 45

# Jump to a specific track ID from the player's queue (for players supporting MPRIS TrackList, e.g., VLC, Strawberry)
mpris_widget goto /org/mpris/MediaPlayer2/Track/2
mpris_widget goto vlc /org/mpris/MediaPlayer2/Track/2
```

Add `--no-server` to bypass the background daemon and send the D-Bus command directly:

```bash
mpris_widget play-pause vlc --no-server
```

### 3. List All Active Players
Output a JSON array containing metadata, playback position, length, and queue items for all active MPRIS players:

```bash
mpris_widget list
```

#### Example Output
```json
[
  {
    "text": " lemonmusicstudio - Youth Party",
    "class": ["custom-vlc", "paused"],
    "alt": "vlc",
    "tooltip": "(vlc)  lemonmusicstudio - Youth Party",
    "instance": "vlc",
    "state": "Paused",
    "artist": "lemonmusicstudio",
    "title": "Youth Party",
    "album": "Punk Music Music | No Copyright Song",
    "art_url": "file:///path/to/art.jpg",
    "position": 45,
    "length": 243,
    "queue": [
      {
        "id": "/org/mpris/MediaPlayer2/Track/1",
        "artist": "M83",
        "title": "Midnight City",
        "album": "Hurry Up, We’re Dreaming",
        "art_url": "",
        "current": false
      },
      {
        "id": "/org/mpris/MediaPlayer2/Track/2",
        "artist": "lemonmusicstudio",
        "title": "Youth Party",
        "album": "Punk Music Music | No Copyright Song",
        "art_url": "file:///path/to/art.jpg",
        "current": true
      }
    ]
  }
]
```

## Environment Variables & Paths

| Variable / Path | Description | Default |
| :--- | :--- | :--- |
| `MPRIS_WIDGET_OUTPUT_FILE` | File path used to save and restore the active player when `--from-output-file` is passed. | `$HOME/.local/share/mpris_widget/output.txt` |
| Socket Path *(fixed)* | Unix domain socket used by CLI commands to communicate with the background daemon. | `/tmp/mpris_widget.sock` |

### Example
```bash
export MPRIS_WIDGET_OUTPUT_FILE="/tmp/my-custom-player.txt"
mpris_widget --from-output-file
```

## Waybar Example

```json
"custom/media": {
    "exec": "mpris_widget --from-output-file",
    "return-type": "json",
    "on-click": "mpris_widget play-pause",
    "on-scroll-up": "mpris_widget seek 5",
    "on-scroll-down": "mpris_widget seek -5"
}
```
