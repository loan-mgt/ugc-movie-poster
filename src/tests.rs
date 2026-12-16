use super::*;
use std::collections::HashMap;

fn config_result(overrides: &[(&str, &str)]) -> Result<Config, String> {
    let mut env: HashMap<String, String> = HashMap::from([
        (
            "TARGET_URL".to_string(),
            "https://catalogue.test/catalogue-cadeaux.html".to_string(),
        ),
        ("NTFY_URL".to_string(), "https://ntfy.test".to_string()),
        ("NTFY_TOPIC".to_string(), "test_topic".to_string()),
        (
            "STATE_FILE".to_string(),
            "/tmp/poster-state.json".to_string(),
        ),
    ]);
    for (key, value) in overrides {
        env.insert((*key).to_string(), (*value).to_string());
    }
    Config::from_getter(|key| env.get(key).cloned())
}

fn test_config(overrides: &[(&str, &str)]) -> Config {
    config_result(overrides).unwrap()
}

const CATALOGUE: &str = r##"
<!doctype html>
<html>
<head>
  <title>Not a poster</title>
  <script>const fake = '<div class="catalog-list-item"><h3>Une affiche du film SCRIPT</h3></div>';</script>
</head>
<body>
  <h2>Autre section</h2>
  <div class="col-12 col-md-6 catalog-list-item">
    <div class="product-wrapper">
      <img src="place.png" alt="Place">
      <h3>Une affiche du film HORS SECTION</h3>
      <p class="p--medium product-price">100 points</p>
    </div>
  </div>

  <h2 class="title--medium-caps">Cadeaux culture</h2>
  <div class="row">
    <div class="col-12 col-md-6 catalog-list-item">
      <div class="product-wrapper">
        <div class="img-wrapper"><img src="https://cdn.test/posters/vod.jpg" alt="Un film en VOD"></div>
        <div class="text-wrapper">
          <h3>Un film en VOD</h3>
          <p class="p--medium product-price">150 points</p>
        </div>
      </div>
      <div class="catalog-list-item-text"><div class="row"><div class="col-12"><p class="p--medium">En location</p></div>
      <div class="col-12"><a href="product.html?id=101" class="cta cta--pink btn-responsive"><span>J'en profite</span></a></div></div></div>
    </div>

    <div class="col-12 col-md-6 catalog-list-item">
      <div class="product-wrapper">
        <div class="img-wrapper"><img src="https://cdn.test/posters/one.png" alt="Une affiche du film FILM UN"></div>
        <div class="text-wrapper">
          <h3>Une affiche du film FILM UN</h3>
          <p class="p--medium product-price">  250 points   </p>
        </div>
      </div>
      <div class="catalog-list-item-text"><div class="row">
        <div class="col-12"><p class="p--medium"> En salles le 2 d&eacute;cembre 2026 </p></div>
        <div class="col-12"><a href="product.html?id=202" class="cta cta--pink btn-responsive"><span>J'en profite</span></a></div>
      </div></div>
    </div>

    <div class="col-12 col-md-6 catalog-list-item">
      <div class="product-wrapper">
        <div class="img-wrapper"><img src="posters/two.png" alt="Une affiche aux choix du film FILM &Ecirc;T&Eacute;"></div>
        <div class="text-wrapper">
          <h3>Une affiche aux choix du film FILM &Ecirc;T&Eacute;</h3>
          <p class="p--medium product-price">   Entre 250 et 400 points  </p>
        </div>
      </div>
      <div class="catalog-list-item-text"><div class="row">
        <div class="col-12"><p class="p--medium"> En salles le 30 d&eacute;cembre 2026 </p></div>
        <div class="col-12"><a href="#" class="cta cta--grey btn-responsive disabled"><span>victime de son succ&egrave;s</span></a></div>
      </div></div>
    </div>

    <div class="col-12 col-md-6 catalog-list-item">
      <div class="product-wrapper">
        <div class="text-wrapper"><h3>Lot de 2 affiches du film SANS IMAGE</h3></div>
      </div>
      <div class="catalog-list-item-text"><div class="row">
        <div class="col-12"><p class="p--medium">En salles le 1er janvier 2027</p></div>
        <div class="col-12"><a href="#" class="cta cta--grey disabled"><span>victime de son succ&egrave;s</span></a></div>
      </div></div>
    </div>
  </div>

  <h2>Autre section finale</h2>
  <div class="col-12 col-md-6 catalog-list-item">
    <div class="product-wrapper">
      <img src="last.png">
      <h3>Une affiche du film APRES</h3>
      <p class="p--medium product-price">300 points</p>
    </div>
  </div>
</body>
</html>
"##;

const TEST_CATALOGUE_URL: &str = "https://catalogue.test/catalogue-cadeaux.html";

#[test]
fn parses_only_posters_from_target_section() {
    let posters = parse_posters(CATALOGUE, TEST_CATALOGUE_URL);
    assert_eq!(posters.len(), 3);

    let first = &posters[0];
    assert_eq!(first.title, "Une affiche du film FILM UN");
    assert_eq!(first.key, "https://cdn.test/posters/one.png");
    assert_eq!(
        first.detail_url.as_deref(),
        Some("https://catalogue.test/product.html?id=202")
    );
    assert_eq!(first.points, "250 points");
    assert_eq!(first.release, "En salles le 2 décembre 2026");
    assert!(first.available);

    let second = &posters[1];
    assert_eq!(second.title, "Une affiche aux choix du film FILM ÊTÉ");
    assert_eq!(
        second.image_url.as_deref(),
        Some("https://catalogue.test/posters/two.png")
    );
    assert_eq!(second.detail_url, None);
    assert_eq!(second.points, "Entre 250 et 400 points");
    assert!(!second.available);

    let no_image = &posters[2];
    assert_eq!(no_image.key, "title:lot de 2 affiches du film sans image");
    assert_eq!(no_image.image_url, None);
    assert!(!no_image.available);
}

#[test]
fn detects_the_word_affiche_without_substring_false_positives() {
    assert!(title_mentions_poster("Une affiche du film EXEMPLE"));
    assert!(title_mentions_poster("Lot de 2 AFFICHES du film X"));
    assert!(title_mentions_poster("Affiche"));
    assert!(!title_mentions_poster("Un afficheur du film X"));
    assert!(!title_mentions_poster("Un film en VOD"));
}

#[test]
fn builds_available_and_sold_out_notifications() {
    let config = test_config(&[("NTFY_PRIORITY", "4")]);
    let posters = parse_posters(CATALOGUE, TEST_CATALOGUE_URL);

    let available = notification_payload(&posters[0], &config, TEST_CATALOGUE_URL);
    assert_eq!(available["topic"], "test_topic");
    assert_eq!(available["title"], "New movie poster: FILM UN");
    assert_eq!(available["priority"], 4);
    assert_eq!(
        available["click"],
        "https://catalogue.test/product.html?id=202"
    );
    let message = available["message"].as_str().unwrap();
    assert!(message.contains("Status: Available to order"));
    assert!(message.contains("Points: 250 points"));
    assert!(message.contains("Release: En salles le 2 décembre 2026"));

    let sold_out = notification_payload(&posters[1], &config, TEST_CATALOGUE_URL);
    assert_eq!(sold_out["title"], "New movie poster: FILM ÊTÉ");
    assert_eq!(sold_out["click"], TEST_CATALOGUE_URL);
    let message = sold_out["message"].as_str().unwrap();
    assert!(message.contains("Status: Sold out"));
    assert!(message.contains("posters/two.png"));
}

#[test]
fn displays_title_unchanged_when_prefix_is_unknown() {
    assert_eq!(
        poster_display_name("Affiche collector"),
        "Affiche collector"
    );
    assert_eq!(
        poster_display_name("Une affiche du film EXEMPLE : PARTIE 2"),
        "EXEMPLE : PARTIE 2"
    );
}

#[test]
fn config_uses_defaults_and_parses_overrides() {
    let config = test_config(&[]);
    assert_eq!(config.target_url, TEST_CATALOGUE_URL);
    assert_eq!(config.interval, Duration::from_secs(3600));
    assert_eq!(config.timeout, Duration::from_secs(30));
    assert_eq!(config.ntfy_url, "https://ntfy.test");
    assert_eq!(config.ntfy_topic, "test_topic");
    assert_eq!(config.ntfy_token, None);
    assert_eq!(config.ntfy_priority, 3);
    assert!(!config.notify_on_first_run);

    let config = test_config(&[
        ("CHECK_INTERVAL_SECONDS", "60"),
        ("NTFY_URL", "http://localhost:8080/ntfy/"),
        ("NTFY_TOKEN", "tk_secret"),
        ("NOTIFY_ON_FIRST_RUN", "YES"),
        ("NTFY_PRIORITY", "5"),
    ]);
    assert_eq!(config.interval, Duration::from_secs(60));
    assert_eq!(config.ntfy_url, "http://localhost:8080/ntfy");
    assert_eq!(config.ntfy_token.as_deref(), Some("tk_secret"));
    assert!(config.notify_on_first_run);
    assert_eq!(config.ntfy_priority, 5);
}

#[test]
fn config_rejects_invalid_and_missing_values() {
    assert!(Config::from_getter(|_| None).is_err());
    for (overrides, marker) in [
        (vec![("TARGET_URL", "")], "TARGET_URL"),
        (vec![("NTFY_URL", "")], "NTFY_URL"),
        (vec![("NTFY_TOPIC", "")], "NTFY_TOPIC"),
        (vec![("NTFY_TOPIC", "bad/topic")], "NTFY_TOPIC"),
        (
            vec![("CHECK_INTERVAL_SECONDS", "0")],
            "CHECK_INTERVAL_SECONDS",
        ),
        (vec![("NTFY_PRIORITY", "6")], "NTFY_PRIORITY"),
        (vec![("NTFY_URL", "ftp://example.com")], "NTFY_URL"),
        (
            vec![("NOTIFY_ON_FIRST_RUN", "maybe")],
            "NOTIFY_ON_FIRST_RUN",
        ),
    ] {
        let err = config_result(&overrides).unwrap_err();
        assert!(
            err.contains(marker),
            "expected error mentioning {marker}, got: {err}"
        );
    }
}

#[test]
fn posts_ntfy_json_with_bearer_token() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut data = Vec::new();
        let mut buffer = [0u8; 4096];
        let header_end = loop {
            let read = stream.read(&mut buffer).unwrap();
            assert!(read > 0, "client closed before sending headers");
            data.extend_from_slice(&buffer[..read]);
            if let Some(position) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                break position;
            }
        };
        let headers = String::from_utf8_lossy(&data[..header_end]).to_ascii_lowercase();
        let content_length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        while data.len() < header_end + 4 + content_length {
            let read = stream.read(&mut buffer).unwrap();
            assert!(read > 0, "client closed before sending body");
            data.extend_from_slice(&buffer[..read]);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
            .unwrap();
        let body = String::from_utf8_lossy(&data[header_end + 4..]).to_string();
        (headers, body)
    });

    let ntfy_url = format!("http://{address}");
    let config = test_config(&[("NTFY_URL", &ntfy_url), ("NTFY_TOKEN", "tk_test")]);
    let posters = parse_posters(CATALOGUE, TEST_CATALOGUE_URL);
    let agent = build_agent(&config);
    send_notification(&agent, &config, &posters[0], TEST_CATALOGUE_URL).unwrap();

    let (headers, body) = server.join().unwrap();
    assert!(headers.starts_with("post / http/1.1"));
    assert!(headers.contains(&format!("host: {address}")));
    assert!(headers.contains("authorization: bearer tk_test"));
    assert!(headers.contains("content-type: application/json"));
    let payload: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["topic"], "test_topic");
    assert_eq!(payload["title"], "New movie poster: FILM UN");
}

#[test]
fn state_round_trips_and_is_sorted() {
    let dir = env::temp_dir().join(format!(
        "poster-watcher-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let path = dir.join("state.json");
    let seen = BTreeSet::from(["b".to_string(), "a".to_string()]);

    save_seen(&path, &seen).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap().trim(),
        "[\n  \"a\",\n  \"b\"\n]"
    );
    assert_eq!(load_seen(&path).unwrap(), seen);
    assert!(load_seen(&dir.join("missing.json")).is_err());

    fs::write(&path, b"not json").unwrap();
    assert!(load_seen(&path).is_err());

    let _ = fs::remove_dir_all(&dir);
}
