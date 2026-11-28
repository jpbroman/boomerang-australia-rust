use std::io::{BufReader, Cursor, Write};
use std::net::TcpListener;
use std::time::Duration;

use boomerang_australia::game::{activity_prompt, card_prompt};
use boomerang_australia::protocol::{
    decode_frame, detect_hello, encode_frame, render_prompt, validate_answer, Answer, Choice,
    Finish, Hello, Message, Prompt, PromptMode,
};

fn pair() -> (std::net::TcpStream, std::net::TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let client = std::net::TcpStream::connect(address).unwrap();
    let (server, _) = listener.accept().unwrap();
    (client, server)
}

fn attribute<'a>(choice: &'a Choice, key: &str) -> Option<&'a str> {
    choice
        .attributes
        .iter()
        .find(|(name, _)| name.as_str() == key)
        .map(|(_, value)| value.as_str())
}

#[test]
fn frame_encoding_uses_utf8_byte_length() {
    let frame = encode_frame('M', "héllo").unwrap();
    let expected = [b'M', b'6', b'\n', b'h', 0xc3, 0xa9, b'l', b'l', b'o'];
    assert_eq!(frame.as_slice(), &expected[..]);

    let decoded = decode_frame(&mut Cursor::new(frame)).unwrap().unwrap();
    assert_eq!(decoded.kind, 'M');
    assert_eq!(decoded.payload, "héllo");

    assert!(encode_frame('M', &"x".repeat(65537)).is_err());
    assert!(encode_frame('\u{e9}', "x").is_err());
}

#[test]
fn json_payloads_match_schema_examples() {
    let hello = Hello {
        v: 1,
        structured: true,
        ui: "web".to_owned(),
    };
    assert_eq!(hello.to_json(), r#"{"v":1,"structured":true,"ui":"web"}"#);
    assert_eq!(Hello::from_json(&hello.to_json()).unwrap(), hello);
    assert!(Hello::from_json(r#"{"v":2,"structured":true,"ui":"web"}"#).is_err());
    assert!(Hello::from_json(r#"{"v":1,"structured":false,"ui":"web"}"#).is_err());

    let message = Message {
        text: "Connected as Player 0.\n".to_owned(),
    };
    assert_eq!(
        message.to_json(),
        r#"{"kind":"message","text":"Connected as Player 0.\n"}"#
    );
    assert_eq!(Message::from_json(&message.to_json()).unwrap(), message);

    let answer = Answer {
        id: "p1".to_owned(),
        value: "A".to_owned(),
    };
    assert_eq!(answer.to_json(), r#"{"id":"p1","value":"A"}"#);
    assert_eq!(Answer::from_json(&answer.to_json()).unwrap(), answer);

    let finish = Finish {
        text: "Game finished.".to_owned(),
    };
    assert_eq!(finish.to_json(), r#"{"kind":"finish","text":"Game finished."}"#);
    assert_eq!(Finish::from_json(&finish.to_json()).unwrap(), finish);

    let prompt = Prompt {
        id: "p1".to_owned(),
        title: "Choose a card to draft.".to_owned(),
        mode: PromptMode::Cards,
        choices: vec![Choice {
            id: "A".to_owned(),
            label: "The Bungle Bungles".to_owned(),
            attributes: vec![
                ("Number".to_owned(), "1".to_owned()),
                ("Region".to_owned(), "Western Australia".to_owned()),
                ("Collection".to_owned(), "Leaves".to_owned()),
                ("Animal".to_owned(), "-".to_owned()),
                ("Activity".to_owned(), "Indigenous Culture".to_owned()),
            ],
        }],
        allow_text: true,
    };
    let encoded = prompt.to_json();
    assert!(encoded.contains(r#""mode":"cards""#));
    assert!(encoded.contains(r#""allowText":true"#));
    assert_eq!(Prompt::from_json(&encoded).unwrap(), prompt);
    assert!(Prompt::from_json(r#"{"kind":"prompt","id":"p1","title":"x","mode":"other","choices":[],"allowText":true}"#).is_err());
}

#[test]
fn detects_hello_with_short_timeout() {
    let (mut client, server) = pair();
    let hello = Hello {
        v: 1,
        structured: true,
        ui: "terminal".to_owned(),
    };
    client
        .write_all(&encode_frame('H', &hello.to_json()).unwrap())
        .unwrap();
    let mut reader = BufReader::new(server);
    assert_eq!(
        detect_hello(&mut reader, Duration::from_millis(200)).unwrap(),
        Some(hello)
    );
}

#[test]
fn unknown_hello_and_missing_hello_fall_back_to_legacy() {
    let (mut client, server) = pair();
    client
        .write_all(
            &encode_frame('H', r#"{"v":2,"structured":true,"ui":"web"}"#).unwrap(),
        )
        .unwrap();
    let mut reader = BufReader::new(server);
    assert_eq!(
        detect_hello(&mut reader, Duration::from_millis(200)).unwrap(),
        None
    );

    let (_client, server) = pair();
    let mut reader = BufReader::new(server);
    assert_eq!(
        detect_hello(&mut reader, Duration::from_millis(30)).unwrap(),
        None
    );
}

#[test]
fn engine_builds_structured_prompts() {
    let cards = card_prompt(false, &[0, 1]);
    assert_eq!(cards.mode, PromptMode::Cards);
    assert_eq!(cards.title, "Choose a card to draft.");
    assert!(cards.allow_text);
    assert_eq!(cards.choices.len(), 2);
    assert_eq!(cards.choices[0].id, "A");
    assert_eq!(cards.choices[0].label, "The Bungle Bungles");
    assert_eq!(attribute(&cards.choices[0], "Number"), Some("1"));
    assert_eq!(attribute(&cards.choices[0], "Region"), Some("Western Australia"));
    assert_eq!(attribute(&cards.choices[0], "Collection"), Some("Leaves"));
    assert_eq!(attribute(&cards.choices[0], "Animal"), Some("-"));
    assert_eq!(
        attribute(&cards.choices[0], "Activity"),
        Some("Indigenous Culture")
    );

    let throw = card_prompt(true, &[0]);
    assert_eq!(throw.title, "Choose your hidden Throw card.");

    let activities = activity_prompt(&[(1, 2), (2, 4)]);
    assert_eq!(activities.mode, PromptMode::Buttons);
    assert_eq!(
        activities.title,
        "Choose one activity to score. Each activity can be scored once per game."
    );
    assert_eq!(activities.choices[0].id, "0");
    assert_eq!(activities.choices[0].label, "Skip");
    assert!(activities.choices[0].attributes.is_empty());
    assert_eq!(activities.choices[1].id, "1");
    assert_eq!(activities.choices[1].label, "Bushwalking");
    assert_eq!(attribute(&activities.choices[1], "Points"), Some("2"));
}

#[test]
fn rendered_prompts_match_legacy_text_byte_for_byte() {
    let cards = render_prompt(&card_prompt(false, &[0, 1]));
    assert_eq!(
        cards,
        "\nChoose a card to draft.\n  [A] The Bungle Bungles (1), Western Australia | Leaves | - | Indigenous Culture\n  [B] The Pinnacles (1), Western Australia | - | Kangaroos | Sightseeing\nType a card letter or symbol: "
    );

    let numbers = render_prompt(&activity_prompt(&[(1, 2), (2, 4)]));
    assert_eq!(
        numbers,
        "\nChoose one activity to score. Each activity can be scored once per game.\n  0) Skip\n  1) Bushwalking, 2 points\n  2) Indigenous Culture, 4 points\nType a number: "
    );
}

#[test]
fn answers_are_validated_against_choice_ids() {
    let cards = card_prompt(false, &[0, 1]);
    assert_eq!(validate_answer(&cards, " a ").unwrap(), "A");
    assert!(validate_answer(&cards, "*").is_err());
    assert!(validate_answer(&cards, "Z").is_err());
    assert!(validate_answer(&cards, "").is_err());

    let activities = activity_prompt(&[(1, 2)]);
    assert_eq!(validate_answer(&activities, "0").unwrap(), "0");
    assert_eq!(validate_answer(&activities, "+1").unwrap(), "1");
    assert!(validate_answer(&activities, "9").is_err());
    assert!(validate_answer(&activities, "abc").is_err());

    let text = Prompt {
        id: "p3".to_owned(),
        title: "Anything?".to_owned(),
        mode: PromptMode::Text,
        choices: Vec::new(),
        allow_text: true,
    };
    assert_eq!(validate_answer(&text, " free form ").unwrap(), "free form");
}
