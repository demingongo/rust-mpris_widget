use futures_core::Stream;
use std::collections::{HashMap, HashSet};
use std::future::poll_fn;
use std::pin::Pin;
use std::{
    env,
    error::Error,
    fs,
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    thread::{self, JoinHandle},
};
use tokio::sync::mpsc;
use tokio::time::Duration;
use zbus::names::BusName;
use zbus::zvariant::{OwnedVariant, Variant};
use zbus::{Connection, MatchRule, MessageStream, ObjectPath, OwnedObjectPath, Proxy};

const DEFAULT_OUTPUT_FILE: &str = "$HOME/.local/share/mpris_widget/output.txt";

const SOCK_PATH: &str = "/tmp/mpris_widget.sock";

pub struct InfoResponse {
    code: i32,
    display: String,
    player: String,
    instance: String,
    pub metadata: Option<PlayerMetadata>,
}

pub struct StreamMessage {
    action: String,
    player: String,
    pub action_arg: Option<String>,
}

impl StreamMessage {
    pub fn build(message: String) -> Result<StreamMessage, &'static str> {
        let mut parts = message
            .trim_end_matches(&['\n', '\r', '\0'][..])
            .splitn(3, ' ');

        let action = parts.next().unwrap_or("").to_string();
        let player = parts.next().unwrap_or("").to_string();
        let action_arg = parts
            .next()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        Ok(StreamMessage {
            action,
            player,
            action_arg,
        })
    }

    fn is_empty(&self) -> bool {
        self.action.is_empty()
    }
}

pub struct Config {
    pub action: String,
    pub action_arg: Option<String>, // e.g., Some("10") for seek, Some("/org/mpris/...") for goto
    pub player: String,
    pub no_server: bool,
    from_output_file: bool,
    force_clean_start: bool,
}

impl Config {
    pub fn build(mut args: impl Iterator<Item = String>) -> Result<Config, &'static str> {
        // unnecessary first arg
        args.next();

        let mut extracted_args: Vec<String> = vec![];
        let mut options: Vec<String> = vec![];

        for arg in args {
            if arg.starts_with("--") {
                // it's an optional argument
                options.push(arg);
            } else {
                // it's an argument
                extracted_args.push(arg);
            }
        }

        let mut extracted_args_iter = extracted_args.into_iter();

        // 1st positional arg: action (play-pause, next, seek, position, goto, select, list...)
        let action = extracted_args_iter.next().unwrap_or_default();

        // Remaining positional args depend on whether the action expects a value
        let takes_arg = matches!(action.as_str(), "seek" | "position" | "goto");

        // e.g.: spotify, musikcube, ...
        let (player, action_arg) =
            if takes_arg {
                let second = extracted_args_iter.next();
                let third = extracted_args_iter.next();

                match (second, third) {
                    // e.g. `app seek vlc 10` -> player = "vlc", action_arg = Some("10")
                    (Some(p), Some(val)) => (p, Some(val)),
                    // e.g. `app seek 10` -> player = "", action_arg = Some("10")
                    (Some(val), None) => (String::new(), Some(val)),
                    // e.g. `app seek` -> missing required argument
                    (None, _) => return Err(
                        "This action requires an additional argument (e.g., offset or track ID)",
                    ),
                }
            } else {
                // Standard actions: `app play-pause` or `app play-pause vlc`
                let player = extracted_args_iter.next().unwrap_or_default();
                (player, None)
            };

        let mut no_server = false;
        let mut from_output_file = false;
        let mut force_clean_start = false;

        for arg in options {
            if arg.starts_with("--no-server") {
                no_server = true;
            } else if arg.starts_with("--from-output-file") {
                from_output_file = true;
            } else if arg == "--clean-start" {
                force_clean_start = true;
            }
        }

        Ok(Config {
            action,
            action_arg,
            player,
            no_server,
            from_output_file,
            force_clean_start,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
enum State {
    Playing,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueueItem {
    pub id: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub art_url: String,
    pub current: bool,
}

#[derive(Debug, Clone)]
pub struct PlayerMetadata {
    state: State,
    artist: String,
    title: String,
    art_url: String,
    album: String,
    player: String,
    instance: String,
    position: u64,
    length: u64,
    queue: Vec<QueueItem>,

    separator: String,
    state_paused: String,
    state_playing: String,
    state_stopped: String,
}

impl PlayerMetadata {
    fn create(
        player: &str,
        instance: &str,
        state: &str,
        artist: &str,
        title: &str,
        album: &str,
        art_url: &str,
        position: u64,
        length: u64,
        queue: Vec<QueueItem>,
    ) -> Self {
        let player_state = match state {
            "Playing" => State::Playing,
            "Paused" => State::Paused,
            _ => State::Stopped,
        };
        Self {
            state: player_state,
            artist: String::from(artist),
            title: String::from(title),
            art_url: String::from(art_url),
            album: String::from(album),
            player: String::from(player),
            instance: String::from(instance),
            position,
            length,
            queue,

            separator: String::from(" - "),
            state_paused: String::from(" "),
            state_playing: String::from(""),
            state_stopped: String::from(" "),
        }
    }

    fn get_state_str(&self) -> &str {
        match self.state {
            State::Paused => "Paused",
            State::Playing => "Playing",
            State::Stopped => "Stopped",
        }
    }

    fn get_display(&self) -> String {
        let mut result = String::from("");

        let state_display = match self.state {
            State::Paused => &self.state_paused,
            State::Playing => &self.state_playing,
            State::Stopped => &self.state_stopped,
        };

        if !self.artist.is_empty() {
            if self.player != "mpv" {
                result.push_str(&self.artist);
                result.push_str(&self.separator);
            }
            result.push_str(&self.title);
        } else {
            result.push_str(&self.title);
        }

        // if empty, display player's name
        if result.is_empty() {
            result.push_str(&self.player);
        }

        // prepend state
        result = state_display.to_owned() + result.as_str();

        result
    }

    pub fn to_json_string(&self) -> String {
        let text = self.get_display();
        let state_str = self.get_state_str();
        let state_lower = state_str.to_lowercase();
        let escaped_text = escape(&text);
        let tooltip = format!("({}) {}", self.player, escape_ampersand(&escaped_text));

        let mut json = String::new();
        json.push_str("{");
        json.push_str(&format!("\"text\": \"{}\", ", escaped_text));
        json.push_str(&format!(
            "\"class\": [\"custom-{}\", \"{}\"], ",
            self.player, state_lower
        ));
        json.push_str(&format!("\"alt\": \"{}\", ", self.player));
        json.push_str(&format!("\"tooltip\": \"{}\", ", tooltip));
        json.push_str(&format!("\"instance\": \"{}\", ", escape(&self.instance)));
        json.push_str(&format!("\"state\": \"{}\", ", state_str));
        json.push_str(&format!("\"artist\": \"{}\", ", escape(&self.artist)));
        json.push_str(&format!("\"title\": \"{}\", ", escape(&self.title)));
        json.push_str(&format!("\"album\": \"{}\", ", escape(&self.album)));
        json.push_str(&format!("\"art_url\": \"{}\", ", escape(&self.art_url)));
        json.push_str(&format!("\"position\": {}, ", self.position));
        json.push_str(&format!("\"length\": {}, ", self.length));

        // queue
        json.push_str("\"queue\": [");
        for (i, item) in self.queue.iter().enumerate() {
            if i > 0 {
                json.push_str(", ");
            }
            json.push_str(&format!(
                "{{\"id\": \"{}\", \"artist\": \"{}\", \"title\": \"{}\", \"album\": \"{}\", \"art_url\": \"{}\", \"current\": {}}}",
                escape(&item.id),
                escape(&item.artist),
                escape(&item.title),
                escape(&item.album),
                escape(&item.art_url),
                if item.current { "true" } else { "false" }
            ));
        }
        json.push_str("]");
        json.push_str("}");

        json
    }
}

pub fn escape(v: &String) -> String {
    v.replace(r#"""#, r#"\""#)
}

pub fn escape_ampersand(v: &String) -> String {
    v.replace(r#"&"#, r#"&amp;"#)
}

pub fn get_output_file_path() -> String {
    let mut options = envmnt::ExpandOptions::new();
    options.expansion_type = Some(envmnt::ExpansionType::Unix);
    let parsed_default = envmnt::expand(DEFAULT_OUTPUT_FILE, Some(options));
    env::var("MPRIS_WIDGET_OUTPUT_FILE").unwrap_or_else(|_| String::from(parsed_default))
}

async fn next_signal(
    stream: &mut zbus::MessageStream,
) -> Option<Result<zbus::Message, zbus::Error>> {
    poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await
}

async fn fetch_list(
    connection: &Connection,
    no_tracklist_players: &mut HashSet<String>,
) -> Result<Vec<PlayerMetadata>, Box<dyn Error>> {
    let dbus_proxy = zbus::fdo::DBusProxy::new(&connection).await?;
    let names = dbus_proxy.list_names().await?;

    let prefix = "org.mpris.MediaPlayer2.";
    let active_mpris_names: Vec<String> = names
        .into_iter()
        .map(|n| n.to_string())
        .filter(|n| n.starts_with(prefix))
        .collect();

    // Evict closed players so the cache doesn't grow indefinitely
    no_tracklist_players.retain(|cached| active_mpris_names.contains(cached));

    let mut players = Vec::new();

    for full_name in &active_mpris_names {
        let instance = full_name.trim_start_matches(prefix);
        let player = instance.split('.').next().unwrap_or(instance);

        let proxy = match Proxy::new(
            connection,
            full_name.as_str(),
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player",
        )
        .await
        {
            Ok(p) => p,
            Err(_) => continue,
        };

        let status: String = proxy
            .get_property("PlaybackStatus")
            .await
            .unwrap_or_else(|_| "Stopped".to_string());

        let metadata: HashMap<String, OwnedVariant> =
            proxy.get_property("Metadata").await.unwrap_or_default();

        let title = extract_string(&metadata, "xesam:title");
        let album = extract_string(&metadata, "xesam:album");
        let art_url = extract_string(&metadata, "mpris:artUrl");
        let artist = extract_artist(&metadata);

        let position_us: i64 = proxy.get_property("Position").await.unwrap_or(0);
        let position = (position_us.max(0) as u64) / 1_000_000;
        let length = extract_length(&metadata);

        let current_track_id = extract_track_id(&metadata);
        let queue = fetch_queue(
            connection,
            full_name,
            &current_track_id,
            no_tracklist_players,
        )
        .await;

        players.push(PlayerMetadata::create(
            player,
            instance,
            status.trim(),
            artist.trim(),
            title.trim(),
            album.trim(),
            art_url.trim(),
            position,
            length,
            queue,
        ));
    }

    Ok(players)
}

async fn fetch_queue(
    connection: &Connection,
    bus_name: &str,
    current_track_id: &str,
    no_tracklist_players: &mut HashSet<String>,
) -> Vec<QueueItem> {
    // Skip players known not to implement TrackList
    if no_tracklist_players.contains(bus_name) {
        return Vec::new();
    }

    let Ok(tracklist_proxy) = Proxy::new(
        connection,
        bus_name,
        "/org/mpris/MediaPlayer2",
        "org.mpris.MediaPlayer2.TrackList",
    )
    .await
    else {
        no_tracklist_players.insert(bus_name.to_string());
        return Vec::new();
    };

    let Ok(track_ids) = tracklist_proxy
        .get_property::<Vec<OwnedObjectPath>>("Tracks")
        .await
    else {
        no_tracklist_players.insert(bus_name.to_string());
        return Vec::new();
    };

    if track_ids.is_empty() {
        return Vec::new();
    }

    let Ok(tracks_metadata) = tracklist_proxy
        .call::<_, _, Vec<HashMap<String, OwnedVariant>>>("GetTracksMetadata", &(track_ids,))
        .await
    else {
        return Vec::new();
    };

    tracks_metadata
        .into_iter()
        .map(|track_meta| {
            let id = extract_track_id(&track_meta);
            let current = !current_track_id.is_empty() && id == current_track_id;

            QueueItem {
                id,
                artist: extract_artist(&track_meta).trim().to_string(),
                title: extract_string(&track_meta, "xesam:title")
                    .trim()
                    .to_string(),
                album: extract_string(&track_meta, "xesam:album")
                    .trim()
                    .to_string(),
                art_url: extract_string(&track_meta, "mpris:artUrl")
                    .trim()
                    .to_string(),
                current,
            }
        })
        .collect()
}

fn extract_string(metadata: &HashMap<String, OwnedVariant>, key: &str) -> String {
    metadata
        .get(key)
        .and_then(|val| <&str>::try_from(val).ok())
        .unwrap_or("")
        .to_string()
}

fn extract_artist(metadata: &HashMap<String, OwnedVariant>) -> String {
    let Some(val) = metadata.get("xesam:artist") else {
        return String::new();
    };

    if let Ok(artists) = Vec::<String>::try_from(val.clone()) {
        return artists.join(", ");
    }

    if let Some(Variant::Str(s)) = Some(&**val) {
        return s.to_string();
    }

    String::new()
}

fn extract_length(metadata: &HashMap<String, OwnedVariant>) -> u64 {
    let Some(val) = metadata.get("mpris:length") else {
        return 0;
    };

    let microseconds = match &**val {
        Variant::I64(v) => (*v).max(0) as u64,
        Variant::U64(v) => *v,
        Variant::I32(v) => (*v).max(0) as u64,
        Variant::U32(v) => *v as u64,
        Variant::F64(v) => (*v).max(0.0) as u64,
        _ => 0,
    };

    microseconds / 1_000_000
}

fn extract_track_id(metadata: &HashMap<String, OwnedVariant>) -> String {
    let Some(val) = metadata.get("mpris:trackid") else {
        return String::new();
    };

    match &**val {
        Variant::ObjectPath(path) => path.to_string(),
        Variant::Str(s) => s.to_string(),
        _ => String::new(),
    }
}

fn send_message_to_server(message: &[u8]) -> Result<(), Box<dyn Error>> {
    let mut stream = UnixStream::connect(SOCK_PATH)?;
    stream.write_all(message)?;
    Ok(())
}

/// Executes an MPRIS media player action via D-Bus
///
/// # Arguments
///
/// * `action_name` - Command for playerctl (e.g.: play-pause, previous, next, ...)
/// * `player` - Name of the player (e.g.: firefox) or instance (e.g.: firefox.instance3303).
/// * `from_output_file` - If true and 'player' argument is empty, look for the player in a file.
pub async fn exec_action(
    connection: &Connection,
    action_name: &str,
    action_arg: Option<&str>,
    player: &str,
    from_output_file: bool,
) -> Result<(), Box<dyn Error>> {
    let mut target_player = player.to_string();
    if target_player.is_empty() && from_output_file {
        let output_file = get_output_file_path();
        if !output_file.is_empty() {
            if let Ok(content) = read_first_line(&output_file) {
                target_player = content.trim().to_string();
            }
        }
    }

    let bus_name = resolve_mpris_bus_name(&connection, &target_player).await?;

    match action_name {
        "play" | "pause" | "play-pause" | "stop" | "next" | "previous" => {
            let method_name = match action_name {
                "play" => "Play",
                "pause" => "Pause",
                "play-pause" => "PlayPause",
                "stop" => "Stop",
                "next" => "Next",
                "previous" => "Previous",
                _ => unreachable!(),
            };

            let proxy = Proxy::new(
                &connection,
                bus_name,
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.Player",
            )
            .await?;

            proxy.call_method(method_name, &()).await?;
        }

        "seek" => {
            let raw_offset = action_arg
                .filter(|s| !s.trim().is_empty())
                .ok_or("Action 'seek' requires an offset in seconds (e.g., 10 or -5)")?;

            let seconds: f64 = raw_offset
                .trim()
                .parse()
                .map_err(|_| format!("Invalid seek offset: '{}'", raw_offset))?;

            let offset_us = (seconds * 1_000_000.0) as i64;

            let proxy = Proxy::new(
                &connection,
                bus_name,
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.Player",
            )
            .await?;

            proxy.call_method("Seek", &(offset_us,)).await?;
        }

        "position" => {
            let raw_pos = action_arg
                .filter(|s| !s.trim().is_empty())
                .ok_or("Action 'position' requires a timestamp in seconds (e.g., 45)")?;

            let seconds: f64 = raw_pos
                .trim()
                .parse()
                .map_err(|_| format!("Invalid position timestamp: '{}'", raw_pos))?;

            let position_us = (seconds.max(0.0) * 1_000_000.0) as i64;

            let proxy = Proxy::new(
                &connection,
                bus_name,
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.Player",
            )
            .await?;

            // MPRIS SetPosition requires the current track's ObjectPath as its first argument
            let metadata: HashMap<String, OwnedVariant> = proxy.get_property("Metadata").await?;
            let track_id_str = extract_track_id(&metadata);
            if track_id_str.is_empty() {
                return Err("Cannot set position: player did not report mpris:trackid".into());
            }

            let track_path = ObjectPath::try_from(track_id_str.as_str())?;
            proxy
                .call_method("SetPosition", &(track_path, position_us))
                .await?;
        }

        "goto" => {
            let raw_id = action_arg.filter(|s| !s.trim().is_empty()).ok_or(
                "Action 'goto' requires a track ID (e.g., /org/mpris/MediaPlayer2/Track/1)",
            )?;

            let track_path = ObjectPath::try_from(raw_id.trim())
                .map_err(|e| format!("Invalid track ObjectPath '{}': {}", raw_id, e))?;

            let tracklist_proxy = Proxy::new(
                &connection,
                bus_name,
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.TrackList",
            )
            .await?;

            tracklist_proxy.call_method("GoTo", &(track_path,)).await?;
        }

        _ => return Err(format!("Unsupported MPRIS action: {}", action_name).into()),
    }
    Ok(())
}

/// Finds the active D-Bus name matching the requested player
async fn resolve_mpris_bus_name(
    connection: &Connection,
    target: &str,
) -> Result<BusName<'static>, Box<dyn Error>> {
    let dbus_proxy = zbus::fdo::DBusProxy::new(connection).await?;
    let names = dbus_proxy.list_names().await?;

    let prefix = "org.mpris.MediaPlayer2.";
    let mpris_players: Vec<_> = names
        .into_iter()
        .filter(|name| name.as_str().starts_with(prefix))
        .collect();

    if mpris_players.is_empty() {
        return Err("No active MPRIS players found".into());
    }

    if target.is_empty() {
        return Ok(mpris_players.into_iter().next().unwrap().into());
    }

    let exact_name = format!("{}{}", prefix, target);
    if let Some(found) = mpris_players.iter().find(|n| n.as_str() == exact_name) {
        return Ok(found.clone().into());
    }

    let instance_prefix = format!("{}{}.", prefix, target);
    if let Some(found) = mpris_players
        .iter()
        .find(|n| n.as_str().starts_with(&instance_prefix))
    {
        return Ok(found.clone().into());
    }

    Err(format!("Player '{}' not found on D-Bus", target).into())
}

async fn exec_list_action(connection: &Connection) -> Result<(), Box<dyn Error>> {
    let data_list = fetch_list(connection, &mut HashSet::new()).await?;
    let items: Vec<String> = data_list.iter().map(|d| d.to_json_string()).collect();
    println!("[{}]", items.join(","));
    Ok(())
}

/// Sends a command to the server or executes the action as a fallback.
/// If action_name == "list", it returns a list of metadata.
pub async fn send_action(
    action_name: &String,
    action_arg: Option<&str>,
    player: &String,
    no_server: bool,
    from_output_file: bool,
) -> Result<(), Box<dyn Error>> {
    if action_name.eq("select") {
        if player.is_empty() {
            return Err("'select' command needs another argument (name of the player)".into());
        }
        // send message to select a player on the server
        let message: Vec<u8> = [action_name.as_bytes(), b" ", player.as_bytes()].concat();
        send_message_to_server(message.as_slice())?;
    } else if action_name.eq("list") {
        let connection = Connection::session().await?;
        exec_list_action(&connection).await?;
    } else {
        let connection = Connection::session().await?;
        // try to send message to server
        if no_server {
            exec_action(
                &connection,
                action_name,
                action_arg,
                player,
                from_output_file,
            )
            .await?;
        } else {
            // Format message for your server: "<action> <player>" or "<action> <player> <arg>"
            let message = match action_arg {
                Some(arg) => format!("{} {} {}", action_name, player, arg),
                None => format!("{} {}", action_name, player),
            };
            let result = send_message_to_server(message.as_bytes());

            // fallback, execute directly the action
            if let Err(_) = result {
                exec_action(
                    &connection,
                    action_name,
                    action_arg,
                    player,
                    from_output_file,
                )
                .await?;
            }
        }
    }

    Ok(())
}

fn parse_stream_message(mut stream: UnixStream) -> Option<StreamMessage> {
    let mut buf = [0; 1024];
    let count = std::io::Read::read(&mut stream, &mut buf).unwrap();
    let response = String::from_utf8(buf[..count].to_vec()).unwrap();

    match StreamMessage::build(response) {
        Ok(result) => Some(result),
        _ => None,
    }
}

fn get_first_line<R>(mut rdr: R) -> Result<String, Box<dyn Error>>
where
    R: std::io::BufRead,
{
    let mut first_line = String::new();

    rdr.read_line(&mut first_line)?;

    // Trim the leading hashes and any whitespace
    Ok(first_line)
}

pub fn read_first_line(file_path: &String) -> Result<String, Box<dyn Error>> {
    let file = fs::File::open(file_path)?;
    let buffer = std::io::BufReader::new(file).take(256); // limit number of bytes to be read before returning EOF

    let first_line = get_first_line(buffer)?;

    Ok(if let Some(v) = first_line.split("\n").next() {
        String::from(v) // removed next line
    } else {
        String::new()
    })
}

fn write_to_file(file_path: &String, content: &String) -> Result<(), Box<dyn Error>> {
    fs::write(file_path, content)?;
    Ok(())
}

fn start_server(
    tx: tokio::sync::mpsc::UnboundedSender<StreamMessage>,
    no_server: bool,
    force_clean_start: bool,
) -> JoinHandle<()> {
    thread::spawn(move || {
        if no_server {
            // end thread here
            return;
        }

        if force_clean_start {
            let _ = std::fs::remove_file(SOCK_PATH);
        }

        // listen to Unix socket (https://doc.rust-lang.org/std/os/unix/net/struct.UnixListener.html)
        let listener = match UnixListener::bind(SOCK_PATH) {
            Ok(sock) => {
                if let Ok(Some(err)) = sock.take_error() {
                    eprintln!("Got listener error: {err:?}");
                }
                Some(sock)
            }
            err => {
                eprintln!("Got listener error: {err:?}");
                None
            }
        };

        if let Some(sock) = listener {
            // listen to incoming streams (clients)
            for stream in sock.incoming() {
                //println!("incoming stream");
                match stream {
                    Ok(stream) => {
                        let message = parse_stream_message(stream);

                        if let Some(stream_message) = message {
                            // do something
                            if stream_message.is_empty() {
                                // message is empty so we are done here
                                break;
                            }
                            // send info to main thread
                            let _ = tx.send(stream_message);
                        } else {
                            // we are done here
                            break;
                        }
                    }
                    Err(err) => {
                        eprintln!("Got socket error: {err:?}");
                        break;
                    }
                }
            }
        }

        std::fs::remove_file(SOCK_PATH).unwrap();
    })
}

pub async fn fetch_info(
    connection: &Connection,
    selected_player: &str,
    no_tracklist_players: &mut HashSet<String>,
) -> Result<InfoResponse, Box<dyn Error>> {
    let mut players = fetch_list(connection, no_tracklist_players).await?;

    // Find the player matching `selected_player` (by instance or player name),
    // or fall back to the first available player.
    let chosen = players
        .iter()
        .position(|p| p.instance == selected_player || p.player == selected_player)
        .map(|idx| players.swap_remove(idx))
        .or_else(|| players.into_iter().next());

    match chosen {
        Some(value) => Ok(InfoResponse {
            code: 0,
            display: value.get_display(),
            player: value.player.clone(),
            instance: value.instance.clone(),
            metadata: Some(value),
        }),
        None => Ok(InfoResponse {
            code: 0,
            display: String::new(),
            player: String::new(),
            instance: String::new(),
            metadata: None,
        }),
    }
}

///
/// Prints json element or empty string if metadata is empty
fn print_one_json_element(info: &InfoResponse) {
    match &info.metadata {
        Some(meta) if !info.display.is_empty() => {
            println!("{}", meta.to_json_string());
        }
        _ => {
            println!("");
        }
    }
}

pub async fn run(config: Config) -> Result<(), Box<dyn Error>> {
    if !config.action.is_empty() {
        // do action
        send_action(
            &config.action,
            config.action_arg.as_deref(),
            &config.player,
            config.no_server,
            config.from_output_file,
        )
        .await?;
    } else {
        let mut current_display = String::new();
        let mut current_player: String = String::new();
        let mut current_instance: String = String::new();
        let mut current_art_url = String::new();
        let mut current_length: u64 = 0;
        let mut current_position: u64 = 0;
        let mut current_queue: Vec<QueueItem> = Vec::new();

        // Use tokio::sync::mpsc so `rx.recv().await` wakes immediately on sock
        let (tx, mut rx) = mpsc::unbounded_channel::<StreamMessage>();
        let handle = start_server(tx, config.no_server, config.force_clean_start);

        let connection = Connection::session().await?;
        let mut no_tracklist_players: HashSet<String> = HashSet::new();

        let props_rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .member("PropertiesChanged")
            .path("/org/mpris/MediaPlayer2")
            .build()?;

        let tracklist_rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.mpris.MediaPlayer2.TrackList")
            .path("/org/mpris/MediaPlayer2")
            .build()?;

        let name_owner_rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender("org.freedesktop.DBus")
            .interface("org.freedesktop.DBus")
            .member("NameOwnerChanged")
            .build()?;

        let mut props_stream = MessageStream::for_match_rule(props_rule, &connection, None).await?;
        let mut tracklist_stream =
            MessageStream::for_match_rule(tracklist_rule, &connection, None).await?;
        let mut name_owner_stream =
            MessageStream::for_match_rule(name_owner_rule, &connection, None).await?;
        // Initial fetch on startup so the widget displays immediately
        let mut needs_refresh = true;
        // In case no player is running at startup
        let mut initialized = false;
        let mut force_seek_print = false;

        // Optional slow fallback timer (3s) for players like VLC that mutate Tracks without signals
        let mut fallback_interval = tokio::time::interval(Duration::from_secs(3));
        fallback_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            if needs_refresh {
                let mut info =
                    fetch_info(&connection, &current_instance, &mut no_tracklist_players).await?;

                if info.code != 0 {
                    break;
                }

                let mut it_should_print = !initialized || force_seek_print;
                let mut it_should_update_output_file = !initialized;

                let mut track_or_player_changed = false;

                if !current_display.eq(&info.display) {
                    track_or_player_changed = true;
                    current_display = info.display.clone();
                    it_should_print = true;
                }

                if !current_player.eq(&info.player) {
                    track_or_player_changed = true;
                    current_player = info.player.clone();
                    it_should_print = true;
                    it_should_update_output_file = true;
                }

                if !current_instance.eq(&info.instance) {
                    track_or_player_changed = true;
                    current_instance = info.instance.clone();
                    it_should_print = true;
                    it_should_update_output_file = true;
                }

                let new_art_url = info
                    .metadata
                    .as_ref()
                    .map(|m| m.art_url.as_str())
                    .unwrap_or("");
                
                if current_art_url != new_art_url {
                    current_art_url = new_art_url.to_string();
                    it_should_print = true;
                }

                let new_length = info
                    .metadata
                    .as_ref()
                    .map(|m| m.length)
                    .unwrap_or(0);
                let new_position = info
                    .metadata
                    .as_ref()
                    .map(|m| m.position)
                    .unwrap_or(0);

                // Detect transient MediaSession reset during buffering (length & position both drop to 0 on the same track)
                // (e.g.; on Firefox/YouTube when seeking position)
                let is_transient_reset = !track_or_player_changed
                    && new_length == 0
                    && new_position == 0
                    && current_length > 0;

                if is_transient_reset {
                    if let Some(ref mut meta) = info.metadata {
                        meta.length = current_length;
                        meta.position = current_position;
                    }
                } else {
                    // Save latest valid position silently (does NOT trigger `it_should_print`)
                    current_position = new_position;
                
                    if current_length != new_length {
                        current_length = new_length;
                        it_should_print = true;
                    }
                }

                let new_queue = info
                    .metadata
                    .as_ref()
                    .map(|m| m.queue.as_slice())
                    .unwrap_or(&[]);

                if current_queue.as_slice() != new_queue {
                    current_queue = new_queue.to_vec();
                    it_should_print = true;
                }              

                if it_should_print {
                    print_one_json_element(&info);
                }

                if it_should_update_output_file && config.from_output_file {
                    let output_file = get_output_file_path();
                    if !output_file.is_empty() {
                        if let Err(err) = write_to_file(&output_file, &current_player) {
                            eprintln!("write_to_file error: {} => {}", output_file, err);
                        }
                    }
                }

                initialized = true;
                needs_refresh = false;
                force_seek_print = false;
            }

            // Sleep at 0% CPU until a D-Bus signal, socket command, or Ctrl+C arrives
            tokio::select! {
                Some(message) = rx.recv() => {
                    if message.action.eq("select") {
                        current_player = String::from(&message.player);
                        current_instance = message.player;
                        needs_refresh = true;
                    } else if message.action.eq("refresh") {
                        // Force a fresh D-Bus read and print current metadata
                        // (useful to get position/metadata without disturbing playback)
                        force_seek_print = true;
                        needs_refresh = true;
                    } else {
                        let target = if !message.player.is_empty() {
                            &message.player
                        } else {
                            &current_instance
                        };

                        let is_current_player = message.player.is_empty()
                            || message.player == current_player
                            || message.player == current_instance;

                        let is_seek_action = matches!(message.action.as_str(), "seek" | "position");

                        let result = exec_action(
                            &connection,
                            &message.action,
                            message.action_arg.as_deref(),
                            target,
                            false,
                        )
                        .await;

                        if let Err(err) = result {
                            eprintln!("Error (exec_action): {err:?}");
                        } else {
                            if is_current_player && is_seek_action {
                                // Brief pause so the player updates D-Bus Position before we read it
                                tokio::time::sleep(Duration::from_millis(50)).await;
                                force_seek_print = true;
                            }
                            needs_refresh = true;
                        }
                    }
                }

                Some(Ok(_)) = next_signal(&mut props_stream) => {
                    needs_refresh = true;
                }

                Some(Ok(_)) = next_signal(&mut tracklist_stream) => {
                    needs_refresh = true;
                }

                Some(Ok(msg)) = next_signal(&mut name_owner_stream) => {
                    let is_mpris = msg.body()
                        .deserialize::<(String, String, String)>()
                        .map(|(name, _, _)| name.starts_with("org.mpris.MediaPlayer2."))
                        .unwrap_or(false);
                    if is_mpris {
                        needs_refresh = true;
                    }
                }

                _ = fallback_interval.tick() => {
                    needs_refresh = true;
                }

                _ = tokio::signal::ctrl_c() => {
                    println!();
                    let output_file = get_output_file_path();
                    if !output_file.is_empty() && config.from_output_file {
                        if let Err(err) = write_to_file(&output_file, &String::new()) {
                            eprintln!("write_to_file error: {} => {}", output_file, err);
                        }
                    }
                    break;
                }
            }
        }

        if !config.no_server {
            // send message to stop server
            send_message_to_server(b" ")?;
        }

        handle.join().unwrap();
    }

    Ok(())
}
