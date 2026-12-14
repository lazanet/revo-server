//! The news an operator posts, as PES 2017 and PES 2021 read it: the title list
//! and one item's body, through the chain a listener serves and out through the
//! wire encoding. See `pes_era_keyvalue::pes2021_news`.

use pes_era_keyvalue::envelope::{self, BodyFormat};
use pes_era_keyvalue::gateinfo::{GateInfo, InformationFeed, InformationItem};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_proto::crypt::{BlowfishOrder, LoginCipher, BLOWFISH_PES2013};
use pes_proto::{KvMessage, Title};

fn config(feed: &InformationFeed) -> Pes2021Config {
    Pes2021Config {
        info: GateInfo::default().with_information_feed(feed.clone()),
        ..Default::default()
    }
}

fn ask(title: Title, config: &Pes2021Config, command: &str, id: Option<i64>) -> KvMessage {
    let mut request = KvMessage::new();
    request
        .set_text("msg", command)
        .set_num("rqid", 5)
        .set_text("svrtype", "GATE");
    if let Some(id) = id {
        request
            .set_num("announce_id", id)
            .set_text("is_private", "NO");
    }
    let reply = profile(title, config).answer(&request);
    // What the client receives: the reply through this generation's own
    // encoding and back, nested records included.
    let cipher =
        LoginCipher::with_order(&BLOWFISH_PES2013, BlowfishOrder::Standard).expect("a key");
    let body =
        envelope::encode_body_for(BodyFormat::MessagePack, &cipher, &reply).expect("encodes");
    envelope::decode_body_for(BodyFormat::MessagePack, &cipher, &body).expect("decodes")
}

#[test]
fn a_posted_item_is_listed_and_its_body_is_read_back_in_both_titles() {
    let feed = InformationFeed::new(vec![InformationItem::new(
        4,
        1_790_000_000,
        "Maintenance",
        "Down at noon.",
    )]);
    let config = config(&feed);
    for (title, text) in [(Title::Pes2021, "body"), (Title::Pes2017, "text_1")] {
        let list = ask(title, &config, "CMD_GET_GLOBALINFOTITLELIST", None);
        assert_eq!(list.text("result"), Some("NOERR"), "{title}");
        let items = list
            .list("announce_info_list")
            .unwrap_or_else(|| panic!("{title}: {list:?}"));
        assert_eq!(items.len(), 1, "{title}");
        assert_eq!(items[0].text("title"), Some("Maintenance"));
        assert_eq!(items[0].text("announce_type"), Some("NO_BANNER_INFO"));
        let id = items[0].num("announce_id");

        let body = ask(title, &config, "CMD_GET_INFOBODY", id);
        assert_eq!(body.text("result"), Some("NOERR"));
        let info = body
            .record("announce_info")
            .unwrap_or_else(|| panic!("{title}: {body:?}"));
        assert_eq!(info.text(text), Some("Down at noon."), "{title}");
        assert_eq!(
            info.record("announce_basic_info")
                .and_then(|b| b.num("announce_id")),
            id
        );
    }
}

/// The list is read on every request, so an edit made through the web panel
/// reaches the next client without a restart.
#[test]
fn an_edit_reaches_the_next_request() {
    let feed = InformationFeed::default();
    let config = config(&feed);
    let count = || {
        ask(Title::Pes2021, &config, "CMD_GET_GLOBALINFOTITLELIST", None)
            .list("announce_info_list")
            .map_or(0, |l| l.len())
    };
    assert_eq!(count(), 0);
    feed.set(vec![InformationItem::new(1, 1, "New", "Text.")]);
    assert_eq!(count(), 1);
}
