
#[cfg(test)]
mod tests {
    use mpris_widget::{Config, exec_action, read_first_line, send_action};
use zbus::Connection;


    #[test]
    fn play_pause() {
        let action = String::from("play-pause");
        let player = String::new();

        let result = tokio_test::block_on(send_action(&action, None, &player, false, false));

        if let Err(error) = result {
            panic!("'send_action' error: {}", error);
        }
    }

    #[test]
    fn fail_command() {
        let action = String::from("unknown_command");
        let player = String::new();

        let result = tokio_test::block_on(async {
            let connection = Connection::session().await?;
            exec_action(&connection, &action, None, &player, false).await
        });

        assert!(
            result.is_err(),
            "expected 'exec_action' to fail on unknown command, got Ok(())"
        );
    }

    #[test]
    fn select_player_command() {
        let action = String::from("select");
        let player = String::from("mpv");

        let result = tokio_test::block_on(send_action(&action, None, &player, false, false));

        if let Err(error) = result {
            panic!("'send_action' error: {}", error);
        }
    }

    #[test]
    fn list_command() {
        let action = String::from("list");
        let player = String::new();

        let result = tokio_test::block_on(send_action(&action, None, &player, false, false));

        if let Err(error) = result {
            panic!("'send_action' error: {}", error);
        }
    }

    #[test]
    fn read_first_line_of_file() {
        let file_path = String::from("./tests/output.txt");
        let expected = "player_name";

        match read_first_line(&file_path) {
            Ok(v) => assert_eq!(v, expected, "first line was '{}', expected '{}'", v, expected),
            Err(error) => panic!("'read_first_line' error: {}", error),
        }
    }

    #[test]
    fn parse_seek_and_goto_args() {
        // Without player
        let cfg = Config::build(
            ["bin", "seek", "-5", "--no-server"]
                .iter()
                .map(|s| s.to_string()),
        )
        .unwrap();
        assert_eq!(cfg.action, "seek");
        assert_eq!(cfg.player, "");
        assert_eq!(cfg.action_arg.as_deref(), Some("-5"));
        assert!(cfg.no_server);

        // With player
        let cfg_with_player = Config::build(
            ["bin", "goto", "vlc", "/org/mpris/MediaPlayer2/Track/2"]
                .iter()
                .map(|s| s.to_string()),
        )
        .unwrap();
        assert_eq!(cfg_with_player.action, "goto");
        assert_eq!(cfg_with_player.player, "vlc");
        assert_eq!(
            cfg_with_player.action_arg.as_deref(),
            Some("/org/mpris/MediaPlayer2/Track/2")
        );
    }
}