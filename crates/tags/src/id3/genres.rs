//! ID3 genres: mutagen's GENRES list and TCON's `genres` parsing.

pub const GENRES: [&str; 192] = ["Blues", "Classic Rock", "Country", "Dance", "Disco", "Funk", "Grunge", "Hip-Hop", "Jazz", "Metal", "New Age", "Oldies", "Other", "Pop", "R&B", "Rap", "Reggae", "Rock", "Techno", "Industrial", "Alternative", "Ska", "Death Metal", "Pranks", "Soundtrack", "Euro-Techno", "Ambient", "Trip-Hop", "Vocal", "Jazz+Funk", "Fusion", "Trance", "Classical", "Instrumental", "Acid", "House", "Game", "Sound Clip", "Gospel", "Noise", "Alt. Rock", "Bass", "Soul", "Punk", "Space", "Meditative", "Instrumental Pop", "Instrumental Rock", "Ethnic", "Gothic", "Darkwave", "Techno-Industrial", "Electronic", "Pop-Folk", "Eurodance", "Dream", "Southern Rock", "Comedy", "Cult", "Gangsta Rap", "Top 40", "Christian Rap", "Pop/Funk", "Jungle", "Native American", "Cabaret", "New Wave", "Psychedelic", "Rave", "Showtunes", "Trailer", "Lo-Fi", "Tribal", "Acid Punk", "Acid Jazz", "Polka", "Retro", "Musical", "Rock & Roll", "Hard Rock", "Folk", "Folk-Rock", "National Folk", "Swing", "Fast-Fusion", "Bebop", "Latin", "Revival", "Celtic", "Bluegrass", "Avantgarde", "Gothic Rock", "Progressive Rock", "Psychedelic Rock", "Symphonic Rock", "Slow Rock", "Big Band", "Chorus", "Easy Listening", "Acoustic", "Humour", "Speech", "Chanson", "Opera", "Chamber Music", "Sonata", "Symphony", "Booty Bass", "Primus", "Porn Groove", "Satire", "Slow Jam", "Club", "Tango", "Samba", "Folklore", "Ballad", "Power Ballad", "Rhythmic Soul", "Freestyle", "Duet", "Punk Rock", "Drum Solo", "A Cappella", "Euro-House", "Dance Hall", "Goa", "Drum & Bass", "Club-House", "Hardcore", "Terror", "Indie", "BritPop", "Afro-Punk", "Polsk Punk", "Beat", "Christian Gangsta Rap", "Heavy Metal", "Black Metal", "Crossover", "Contemporary Christian", "Christian Rock", "Merengue", "Salsa", "Thrash Metal", "Anime", "JPop", "Synthpop", "Abstract", "Art Rock", "Baroque", "Bhangra", "Big Beat", "Breakbeat", "Chillout", "Downtempo", "Dub", "EBM", "Eclectic", "Electro", "Electroclash", "Emo", "Experimental", "Garage", "Global", "IDM", "Illbient", "Industro-Goth", "Jam Band", "Krautrock", "Leftfield", "Lounge", "Math Rock", "New Romantic", "Nu-Breakz", "Post-Punk", "Post-Rock", "Psytrance", "Shoegaze", "Space Rock", "Trop Rock", "World Music", "Neoclassical", "Audiobook", "Audio Theatre", "Neue Deutsche Welle", "Podcast", "Indie Rock", "G-Funk", "Dubstep", "Garage Rock", "Psybient"];

fn by_id(id: &str) -> String {
    match id {
        "CR" => "Cover".into(),
        "RX" => "Remix".into(),
        _ => match id.parse::<usize>() {
            Ok(n) if n < GENRES.len() && id.bytes().all(|c| c.is_ascii_digit()) => GENRES[n].into(),
            _ => "Unknown".into(),
        },
    }
}

/// TCON.genres: each value as a genre name. "13" is Pop, "(13)(RX)Pop" is Pop, Remix; an empty value is dropped.
pub fn parse(values: &[String]) -> Vec<String> {
    let mut genres = Vec::new();
    for value in values {
        if crate::util::is_decimal(value) && value.parse::<u128>().is_ok_and(|n| n < 256) {
            let n: usize = value.parse().unwrap_or(usize::MAX);
            genres.push(if n < GENRES.len() { GENRES[n].to_string() } else { "Unknown".to_string() });
        } else if value == "CR" {
            genres.push("Cover".into());
        } else if value == "RX" {
            genres.push("Remix".into());
        } else if !value.is_empty() {
            // ((?:\((?P<id>[0-9]+|RX|CR)\))*)(?P<str>.+)?  matched at the start
            let mut new = Vec::new();
            let mut rest = value.as_str();
            loop {
                let Some(inner) = rest.strip_prefix('(') else { break };
                let end = inner.find(')');
                let Some(end) = end else { break };
                let id = &inner[..end];
                let ok = id == "RX" || id == "CR" || (!id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()));
                if !ok {
                    break;
                }
                new.push(by_id(id));
                rest = &inner[end + 1..];
            }
            // `.+` stops at a newline
            let mut name: &str = rest.split('\n').next().unwrap_or("");
            if !name.is_empty() {
                if name.starts_with("((") {
                    name = &name[1..];
                }
                if !new.iter().any(|g| g == name) {
                    new.push(name.to_string());
                }
            }
            genres.extend(new);
        }
    }
    genres
}
