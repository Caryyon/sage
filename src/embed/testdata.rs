//! Test inputs for the embedder checks. Written for these tests; nothing here comes from the
//! eval sets.

/// 50 sentence pairs labelled "paraphrase" (same meaning), "related" (same topic, different
/// claim) or "unrelated".
pub(crate) const SENTENCE_PAIRS: &[(&str, &str, &str)] = &[
    // paraphrase (20)
    (
        "The meeting was moved to Thursday afternoon.",
        "We rescheduled the meeting for Thursday afternoon.",
        "paraphrase",
    ),
    (
        "The server crashed because it ran out of memory.",
        "An out-of-memory error brought the server down.",
        "paraphrase",
    ),
    (
        "She bought a new car last week.",
        "Last week she purchased a new automobile.",
        "paraphrase",
    ),
    (
        "The museum is closed on Mondays.",
        "On Mondays the museum does not open.",
        "paraphrase",
    ),
    (
        "Please restart the router before calling support.",
        "Before you contact support, reboot the router.",
        "paraphrase",
    ),
    (
        "The bridge was built in 1932.",
        "Construction of the bridge was completed in 1932.",
        "paraphrase",
    ),
    (
        "He has lived in Oslo for ten years.",
        "For a decade, he has been living in Oslo.",
        "paraphrase",
    ),
    (
        "The admin console now listens on port 9443.",
        "Port 9443 is where the admin console is served now.",
        "paraphrase",
    ),
    (
        "Children under five travel for free.",
        "Kids younger than five years ride at no cost.",
        "paraphrase",
    ),
    (
        "The recipe calls for two cups of flour.",
        "You need two cups of flour for this recipe.",
        "paraphrase",
    ),
    (
        "Our team won the championship this year.",
        "This year the championship was won by our team.",
        "paraphrase",
    ),
    (
        "The flight was delayed by three hours.",
        "The plane took off three hours late.",
        "paraphrase",
    ),
    (
        "Water boils at 100 degrees Celsius at sea level.",
        "At sea level, the boiling point of water is 100 °C.",
        "paraphrase",
    ),
    (
        "The library extended its opening hours.",
        "The library is now open for longer each day.",
        "paraphrase",
    ),
    (
        "He forgot his password and was locked out.",
        "Having forgotten his password, he could not log in.",
        "paraphrase",
    ),
    (
        "The company hired twenty new engineers.",
        "Twenty engineers joined the company as new hires.",
        "paraphrase",
    ),
    (
        "It rained heavily all night.",
        "There was a downpour throughout the night.",
        "paraphrase",
    ),
    (
        "The novel was translated into French.",
        "A French translation of the novel was published.",
        "paraphrase",
    ),
    (
        "Backups are kept for thirty days.",
        "We retain backup copies for one month.",
        "paraphrase",
    ),
    (
        "The patient's fever went down overnight.",
        "By morning the patient's temperature had dropped.",
        "paraphrase",
    ),
    // related (15)
    (
        "The meeting was moved to Thursday afternoon.",
        "The meeting agenda includes the budget review.",
        "related",
    ),
    (
        "The server crashed because it ran out of memory.",
        "We added more RAM to the database server.",
        "related",
    ),
    (
        "She bought a new car last week.",
        "Electric cars are becoming cheaper to maintain.",
        "related",
    ),
    (
        "The museum is closed on Mondays.",
        "The museum's new exhibit features Roman coins.",
        "related",
    ),
    (
        "The bridge was built in 1932.",
        "The bridge is painted red every ten years.",
        "related",
    ),
    (
        "He has lived in Oslo for ten years.",
        "Oslo is the capital of Norway.",
        "related",
    ),
    (
        "The admin console now listens on port 9443.",
        "The admin console requires two-factor authentication.",
        "related",
    ),
    (
        "The recipe calls for two cups of flour.",
        "Bake the cake for forty minutes.",
        "related",
    ),
    (
        "Our team won the championship this year.",
        "The stadium seats forty thousand fans.",
        "related",
    ),
    (
        "The flight was delayed by three hours.",
        "The airline lost my suitcase.",
        "related",
    ),
    (
        "Water boils at 100 degrees Celsius at sea level.",
        "Ice melts at zero degrees Celsius.",
        "related",
    ),
    (
        "He forgot his password and was locked out.",
        "Passwords must contain at least twelve characters.",
        "related",
    ),
    (
        "The company hired twenty new engineers.",
        "The engineering team uses Rust for its backend.",
        "related",
    ),
    (
        "The novel was translated into French.",
        "The author's second novel won a literary prize.",
        "related",
    ),
    (
        "The patient's fever went down overnight.",
        "The hospital opened a new pediatric ward.",
        "related",
    ),
    // unrelated (15)
    (
        "The meeting was moved to Thursday afternoon.",
        "Penguins live mostly in the Southern Hemisphere.",
        "unrelated",
    ),
    (
        "The server crashed because it ran out of memory.",
        "She planted tomatoes in the garden.",
        "unrelated",
    ),
    (
        "She bought a new car last week.",
        "The violin concerto was written in D major.",
        "unrelated",
    ),
    (
        "The museum is closed on Mondays.",
        "Compile the kernel with debug symbols enabled.",
        "unrelated",
    ),
    (
        "The bridge was built in 1932.",
        "My cat sleeps most of the day.",
        "unrelated",
    ),
    (
        "He has lived in Oslo for ten years.",
        "Add a pinch of salt to the soup.",
        "unrelated",
    ),
    (
        "The admin console now listens on port 9443.",
        "The volcano last erupted two centuries ago.",
        "unrelated",
    ),
    (
        "The recipe calls for two cups of flour.",
        "The stock market fell sharply on Friday.",
        "unrelated",
    ),
    (
        "Our team won the championship this year.",
        "Photosynthesis converts light into chemical energy.",
        "unrelated",
    ),
    (
        "The flight was delayed by three hours.",
        "The poem uses an unusual rhyme scheme.",
        "unrelated",
    ),
    (
        "Water boils at 100 degrees Celsius at sea level.",
        "Our office dog is named Biscuit.",
        "unrelated",
    ),
    (
        "The library extended its opening hours.",
        "The rocket's second stage failed to ignite.",
        "unrelated",
    ),
    (
        "He forgot his password and was locked out.",
        "The orchestra tuned to an A of 442 hertz.",
        "unrelated",
    ),
    (
        "It rained heavily all night.",
        "The contract must be signed by both parties.",
        "unrelated",
    ),
    (
        "Backups are kept for thirty days.",
        "Giraffes have the same number of neck bones as humans.",
        "unrelated",
    ),
];

/// `n` passages of exactly 200 words, cut from the repository's own documentation (stable,
/// real prose; no network, nothing from the user's data or the eval sets).
pub(crate) fn passages_200_words(n: usize) -> Vec<String> {
    let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    let mut files: Vec<_> = std::fs::read_dir(&docs)
        .expect("docs/ directory")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    files.sort();
    let mut words: Vec<String> = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        words.extend(text.split_whitespace().map(str::to_string));
        if words.len() >= n * 200 {
            break;
        }
    }
    assert!(
        words.len() >= n * 200,
        "not enough text in docs/ for {n} passages"
    );
    words.chunks(200).take(n).map(|c| c.join(" ")).collect()
}
