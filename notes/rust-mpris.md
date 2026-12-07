```json
{
  "type": "state",
  "activePlayer": "spotify",
  "players": ["spotify", "firefox"],
  "playing": true,
  "title": "Midnight City",
  "artist": "M83",
  "album": "Hurry Up, We’re Dreaming",
  "artUrl": "file:///tmp/cover.jpg",
  "position": 45,
  "length": 243,
  "queue": [
    { "id": "/org/mpris/MediaPlayer2/Track/1", "title": "Midnight City", "artist": "M83", "current": true },
    { "id": "/org/mpris/MediaPlayer2/Track/2", "title": "Reunion", "artist": "M83", "current": false }
  ]
}
```

```json
{"cmd": "toggle"}
{"cmd": "next"}
{"cmd": "prev"}
{"cmd": "switch_player", "player": "firefox"}
{"cmd": "goto", "trackId": "/org/mpris/MediaPlayer2/Track/2"}
{"cmd": "seek", "position": 120}
```

Old:
```json
[{
  "text": " lemonmusicstudio - Youth Party", 
  "class": "custom-elisa", 
  "alt": "elisa", 
  "instance": "elisa", 
  "state": "Paused", 
  "artist": "lemonmusicstudio", 
  "title": "Youth Party", 
  "album": "Punk Music Music | No Copyright Song", 
  "art_url": "data:image/png;base64,"
}]
```

New:
```json
[{
  "text": " lemonmusicstudio - Youth Party", 
  "class": "custom-elisa", 
  "alt": "elisa", 
  "instance": "elisa", 
  "state": "Paused", 
  "artist": "lemonmusicstudio", 
  "title": "Youth Party", 
  "album": "Punk Music Music | No Copyright Song", 
  "art_url": "data:image/png;base64,",
  "position": 45,
  "length": 243,
  "queue": [
    { 
      "id": "/org/mpris/MediaPlayer2/Track/1", 
      "artist": "M83", 
      "title": "Midnight City", 
      "album": "Hurry Up, We’re Dreaming", 
      "art_url": "data:image/png;base64,", 
      "current": false 
    },
    { 
      "id": "/org/mpris/MediaPlayer2/Track/2", 
      "artist": "lemonmusicstudio", 
      "title": "Youth Party", 
      "album": "Punk Music Music | No Copyright Song", 
      "art_url": "data:image/png;base64,",
      "current": true 
    }
  ]
}]
```

Todo:
- Remove any leftover playerctl helper functions (get_playerctl_cmd, etc.)
- Switch from polling on a timer to D-Bus PropertiesChanged signals so updates arrive instantly with near-zero idle CPU usage
- Replace manual JSON string building with serde_json (or maybe not, to keep it light)