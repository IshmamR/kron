// Reads a job's role and company from its ad, for the new job form to fill
// in and the user to confirm. It reads only the shapes ads plainly take: a
// labelled line ("Company: …"), a title at the top ("… at Cinder Labs", or
// under the company's name, as LinkedIn's are copied), "About Cinder Labs",
// and the first sentences ("Cinder Labs is a…", "We're hiring a senior
// engineer…"). Anything else is left for the user to type: a wrong guess
// costs them more than an empty field.

const ROLE_LABELS: [&str; 6] = [
    "job title",
    "position title",
    "role title",
    "title",
    "position",
    "role",
];
/// Not "organization": ads label a department so ("Organization: Data
/// Platform").
const COMPANY_LABELS: [&str; 3] = ["company name", "company", "employer"];
/// Words a job's title ends on or is named by, matched as whole words.
const ROLE_WORDS: [&str; 63] = [
    "accountant",
    "administrator",
    "advocate",
    "agent",
    "analyst",
    "animator",
    "apprentice",
    "architect",
    "artist",
    "assistant",
    "associate",
    "auditor",
    "ceo",
    "cfo",
    "chef",
    "consultant",
    "controller",
    "coo",
    "coordinator",
    "copywriter",
    "counsel",
    "cto",
    "designer",
    "developer",
    "director",
    "economist",
    "editor",
    "engineer",
    "executive",
    "fellow",
    "head",
    "instructor",
    "intern",
    "lawyer",
    "lead",
    "manager",
    "marketer",
    "mechanic",
    "nurse",
    "officer",
    "operator",
    "owner",
    "partner",
    "planner",
    "president",
    "principal",
    "producer",
    "programmer",
    "recruiter",
    "representative",
    "researcher",
    "scientist",
    "specialist",
    "statistician",
    "strategist",
    "supervisor",
    "teacher",
    "technician",
    "tester",
    "trainee",
    "translator",
    "vp",
    "writer",
];
/// Words a heading, a place or a department has that a company's name
/// doesn't: "Back to jobs", "Remote", "Engineering".
const NOT_NAME_WORDS: [&str; 40] = [
    "about",
    "apply",
    "back",
    "benefits",
    "careers",
    "culture",
    "description",
    "design",
    "details",
    "engineering",
    "finance",
    "full",
    "hybrid",
    "job",
    "jobs",
    "life",
    "marketing",
    "mission",
    "more",
    "office",
    "onsite",
    "openings",
    "operations",
    "options",
    "overview",
    "perks",
    "position",
    "positions",
    "posting",
    "product",
    "remote",
    "requirements",
    "responsibilities",
    "role",
    "sales",
    "share",
    "summary",
    "team",
    "time",
    "working",
];
/// What "About …" or a sentence starts with when it isn't a company.
const NOT_COMPANIES: [&str; 8] = ["the", "this", "our", "us", "you", "your", "we", "it"];
/// Joins a title to its company: "Senior Engineer at Cinder Labs".
const TITLE_AT: [&str; 2] = [" at ", " @ "];
/// What follows a company's name on a title line: "Cinder Labs (Remote)",
/// "Cinder Labs | LinkedIn".
const AFTER_NAME: [&str; 6] = [" (", " |", " - ", " – ", " — ", " ·"];
/// How a sentence names the company before saying what it is.
const COMPANY_IS: [&str; 10] = [
    " is a ",
    " is an ",
    " is the ",
    " is building ",
    " is hiring ",
    " is looking ",
    " are a ",
    " are an ",
    " are building ",
    " are hiring ",
];
/// What a requirement is after "is a": "Kafka is a plus", not a company.
const NOT_WHAT_A_COMPANY_IS: [&str; 5] = ["plus", "must", "bonus", "requirement", "nice"];
/// How a sentence comes to the role it's hiring for. A bare "need" isn't
/// one: "our clinics need a partner who…".
const HIRING: [&str; 6] = [
    "hiring",
    "looking for",
    "seeking",
    "searching for",
    "recruiting",
    "we need",
];
/// Words that end a role named in a sentence: "an engineer to lead…".
const ROLE_ENDS: [&str; 10] = [
    "to", "for", "who", "with", "that", "in", "on", "at", "and", "based",
];
/// Praise an ad puts before the role, which isn't part of its title.
const PRAISE: [&str; 16] = [
    "brilliant",
    "creative",
    "curious",
    "dedicated",
    "driven",
    "dynamic",
    "enthusiastic",
    "exceptional",
    "experienced",
    "great",
    "highly",
    "motivated",
    "passionate",
    "self-motivated",
    "skilled",
    "talented",
];
/// Words left lowercase inside a title.
const SMALL_WORDS: [&str; 10] = ["a", "an", "and", "at", "for", "in", "of", "on", "or", "the"];
/// Only the top of an ad is read: what it is comes first. A paste longer
/// than this is cut, as it's read again on every keystroke.
const BYTES_READ: usize = 8192;
const LINES_READ: usize = 60;
/// Lines at the top that may be a title, before the ad starts.
const HEADER_LINES: usize = 4;
/// The sentences that may introduce the company: the ad's first, before
/// its requirements, where "Kafka is a plus" would read as one.
const INTRODUCING_SENTENCES: usize = 2;
/// Longer than this, a line is prose, not a title or a name.
const TITLE_WORDS: usize = 10;
const NAME_WORDS: usize = 5;
const FIELD_LENGTH: usize = 100;

/// The role and company an ad gives, where it plainly gives them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct JobAd {
    pub role: Option<String>,
    pub company: Option<String>,
}

impl JobAd {
    pub fn read(description: &str) -> Self {
        let lines: Vec<&str> = start(description)
            .lines()
            .map(|line| {
                line.trim()
                    .trim_start_matches(['#', '*', '-', '•'])
                    .trim()
                    .trim_matches(['*', '_'])
                    .trim()
            })
            .filter(|line| !line.is_empty())
            .take(LINES_READ)
            .collect();
        let header = header(&lines);
        let role = labelled(&lines, &ROLE_LABELS)
            .filter(|role| is_title(role))
            .or_else(|| header.role.clone())
            .or_else(|| hiring(&lines));
        let company = labelled(&lines, &COMPANY_LABELS)
            .filter(|company| is_name(company))
            .or(header.company)
            .or_else(|| about(&lines))
            .or_else(|| company_is(&lines));
        Self {
            role: role.filter(|role| role.chars().count() <= FIELD_LENGTH),
            company: company.filter(|company| company.chars().count() <= FIELD_LENGTH),
        }
    }
}

/// The first `BYTES_READ` of `text`, cut where a character starts.
fn start(text: &str) -> &str {
    let mut end = text.len().min(BYTES_READ);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default()
}

/// "Company: Cinder Labs", or "**Company:** Cinder Labs" in Markdown.
fn labelled(lines: &[&str], labels: &[&str]) -> Option<String> {
    lines.iter().find_map(|line| {
        let (label, value) = line.split_once(':')?;
        let label = label
            .trim()
            .trim_matches(['*', '_'])
            .trim()
            .to_ascii_lowercase();
        let value = value.trim().trim_matches(['*', '_']).trim();
        (labels.contains(&label.as_str()) && !value.is_empty()).then(|| value.to_owned())
    })
}

/// A title among the ad's first lines, with the company after " at ", or
/// on the first line above it as LinkedIn's are copied. A label before it
/// ("Job Opening: Product Manager") is left off.
fn header(lines: &[&str]) -> JobAd {
    let mut found = JobAd::default();
    for (index, line) in lines.iter().take(HEADER_LINES).enumerate() {
        if is_prose(line) {
            break;
        }
        let line = line
            .split_once(": ")
            .map_or(*line, |(_, title)| title.trim());
        let (role, company) = match TITLE_AT.iter().find_map(|at| line.split_once(at)) {
            Some((role, company)) => (role.trim(), Some(name_on_title_line(company))),
            None => (line, None),
        };
        if !is_title(role) {
            continue;
        }
        found.role = Some(role.to_owned());
        found.company = company
            .filter(|company| is_name(company))
            .or_else(|| {
                let first = *lines.first()?;
                (index == 1 && is_name(first)).then_some(first)
            })
            .map(str::to_owned);
        break;
    }
    found
}

/// The company's name after " at ", without what a page puts after it.
fn name_on_title_line(text: &str) -> &str {
    AFTER_NAME
        .iter()
        .filter_map(|after| text.find(after))
        .min()
        .and_then(|end| text.get(..end))
        .unwrap_or(text)
        .trim()
        .trim_end_matches(['!', '.', ','])
}

/// "About Cinder Labs", as a heading.
fn about(lines: &[&str]) -> Option<String> {
    lines.iter().find_map(|line| {
        let name = line
            .strip_prefix("About ")?
            .trim_end_matches([':', '?', '!', '.'])
            .trim();
        let first = name.split_whitespace().next()?.to_ascii_lowercase();
        (!NOT_COMPANIES.contains(&first.as_str()) && is_name(name)).then(|| name.to_owned())
    })
}

/// "Cinder Labs is a…" or "At Cinder Labs, we…", in the ad's first
/// sentences.
fn company_is(lines: &[&str]) -> Option<String> {
    lines
        .iter()
        .filter(|line| is_prose(line))
        .flat_map(|line| sentences(line))
        .take(INTRODUCING_SENTENCES)
        .find_map(|sentence| {
            let name = match sentence.strip_prefix("At ") {
                Some(rest) => rest.split_once(", ")?.0,
                None => {
                    let (name, what) = COMPANY_IS.iter().find_map(|is| sentence.split_once(is))?;
                    let what = what.split_whitespace().next()?.to_ascii_lowercase();
                    if NOT_WHAT_A_COMPANY_IS.contains(&what.trim_end_matches(['.', ','])) {
                        return None;
                    }
                    name
                }
            };
            let first = name.split_whitespace().next()?.to_ascii_lowercase();
            (is_name(name) && !NOT_COMPANIES.contains(&first.as_str())).then(|| name.to_owned())
        })
}

/// "We're hiring a senior Android engineer.", read up to the words that
/// end a role, without the praise before it.
fn hiring(lines: &[&str]) -> Option<String> {
    lines
        .iter()
        .flat_map(|line| sentences(line))
        .find_map(|sentence| {
            let lower = sentence.to_ascii_lowercase();
            let start = HIRING.iter().find_map(|verb| {
                [" a ", " an "].iter().find_map(|article| {
                    let wanted = format!("{verb}{article}");
                    lower
                        .find(&wanted)
                        .filter(|&at| {
                            at.checked_sub(1)
                                .and_then(|before| lower.as_bytes().get(before))
                                .is_none_or(|before| !before.is_ascii_alphanumeric())
                        })
                        .map(|at| at + wanted.len())
                })
            })?;
            let rest = sentence.get(start..)?;
            let mut words: Vec<&str> = rest
                .split([',', ';', ':', '(', ')', '!', '—', '–'])
                .next()?
                .split_whitespace()
                .take_while(|word| !ROLE_ENDS.contains(&word.to_ascii_lowercase().as_str()))
                .take(TITLE_WORDS)
                .collect();
            while words
                .first()
                .is_some_and(|word| PRAISE.contains(&word.to_ascii_lowercase().as_str()))
            {
                words.remove(0);
            }
            // An emoji or a stray dash after the title isn't part of it.
            while words
                .last()
                .is_some_and(|word| !word.chars().any(char::is_alphanumeric))
            {
                words.pop();
            }
            let phrase = words.join(" ");
            let phrase = phrase.trim_end_matches('.');
            is_title(phrase).then(|| title_case(phrase))
        })
}

fn sentences(line: &str) -> impl Iterator<Item = &str> {
    line.split(". ").map(str::trim)
}

/// A line that reads as a sentence, which a title or a name isn't.
fn is_prose(line: &str) -> bool {
    line.ends_with(['.', '!', '?']) || line.split_whitespace().count() > TITLE_WORDS
}

/// A job's title: short, and ending on what the job is ("Senior Engineer",
/// "Engineer, Payments", "Head of Engineering"), not a sentence that has a
/// role word in it ("Lead the future of payments").
fn is_title(text: &str) -> bool {
    if is_prose(text) {
        return false;
    }
    let main = text
        .split([',', '(', '|'])
        .next()
        .unwrap_or_default()
        .split(" - ")
        .next()
        .unwrap_or_default();
    let words: Vec<String> = words_of(main).collect();
    let is_role = |word: &String| ROLE_WORDS.contains(&word.as_str());
    words.last().is_some_and(is_role)
        || words
            .windows(2)
            .any(|pair| is_role(&pair[0]) && pair[1] == "of")
}

/// A short capitalised name, with no word of a heading, a place, a role or
/// a count in it.
fn is_name(text: &str) -> bool {
    let words = text.split_whitespace().count();
    (1..=NAME_WORDS).contains(&words)
        && text.chars().next().is_some_and(char::is_uppercase)
        && !text.ends_with('.')
        && !text.contains(',')
        && !has_role_word(text)
        && !words_of(text).any(|word| {
            NOT_NAME_WORDS.contains(&word.as_str())
                || word.chars().all(|character| character.is_ascii_digit())
        })
}

fn has_role_word(text: &str) -> bool {
    words_of(text).any(|word| ROLE_WORDS.contains(&word.as_str()))
}

fn words_of(text: &str) -> impl Iterator<Item = String> {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

/// "senior full-stack engineer" as "Senior Full-Stack Engineer". A word
/// with capitals of its own, as "iOS" or "ML", keeps them.
fn title_case(phrase: &str) -> String {
    phrase
        .split(' ')
        .enumerate()
        .map(|(index, word)| {
            if word.chars().any(char::is_uppercase) || (index > 0 && SMALL_WORDS.contains(&word)) {
                return word.to_owned();
            }
            word.split('-')
                .map(|part| {
                    let mut characters = part.chars();
                    characters.next().map_or_else(String::new, |first| {
                        first.to_uppercase().chain(characters).collect()
                    })
                })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(description: &str) -> (Option<String>, Option<String>) {
        let ad = JobAd::read(description);
        (ad.role, ad.company)
    }

    fn found(role: Option<&str>, company: Option<&str>) -> (Option<String>, Option<String>) {
        (role.map(str::to_owned), company.map(str::to_owned))
    }

    #[test]
    fn labelled_lines_give_both() {
        assert_eq!(
            read(
                "Job title: Senior Rust Engineer\nCompany: Cinder Labs\nLocation: Dhaka\n\nWe build…"
            ),
            found(Some("Senior Rust Engineer"), Some("Cinder Labs"))
        );
    }

    #[test]
    fn a_title_at_the_top_gives_the_role_and_its_company_after_at() {
        assert_eq!(
            read(
                "Senior Backend Engineer at Cinder Labs\nRemote · Full-time\n\nWe build payment rails."
            ),
            found(Some("Senior Backend Engineer"), Some("Cinder Labs"))
        );
        assert_eq!(
            read("## Frontend Engineer, Rider App\n\nTolly runs on-demand rides in Dhaka."),
            found(Some("Frontend Engineer, Rider App"), None),
            "a company that isn't introduced isn't guessed"
        );
    }

    #[test]
    fn a_linkedin_copy_gives_the_company_above_the_title() {
        assert_eq!(
            read(
                "Cinder Labs\nSenior Rust Engineer\nDhaka, Bangladesh · 2 days ago · 40 applicants\n\nAbout the job\nWe build the ingest pipeline."
            ),
            found(Some("Senior Rust Engineer"), Some("Cinder Labs"))
        );
        assert_eq!(
            read("Job description\nSenior Rust Engineer\n\nWe build the ingest pipeline."),
            found(Some("Senior Rust Engineer"), None),
            "a heading isn't a company"
        );
    }

    #[test]
    fn the_first_sentences_give_them_where_the_top_doesnt() {
        assert_eq!(
            read(
                "Ledgerline is a B2B invoicing platform. We need a senior full-stack engineer to lead a team of four."
            ),
            found(Some("Senior Full-Stack Engineer"), Some("Ledgerline"))
        );
        assert_eq!(
            read(
                "Corvid AI trains large language models for legal teams. We need a head of ML infrastructure.\n\nAbout Corvid AI\nFounded in 2021."
            ),
            found(Some("Head of ML Infrastructure"), Some("Corvid AI"))
        );
        assert_eq!(
            read(
                "At Quayside Bank, we move money safely. We're hiring a principal engineer for our developer platform team."
            ),
            found(Some("Principal Engineer"), Some("Quayside Bank"))
        );
        assert_eq!(
            read(
                "Hearthly is a smart-home startup. We need a mobile lead to manage our team of six iOS and Android engineers."
            ),
            found(Some("Mobile Lead"), Some("Hearthly"))
        );
        assert_eq!(
            read(
                "Fenwick Health builds software for hospitals. We're hiring a VP of Product to lead 15 product managers."
            ),
            found(Some("VP of Product"), None)
        );
    }

    #[test]
    fn prose_alone_isnt_guessed_from() {
        assert_eq!(
            read(
                "We are a fast-growing team building tools for teachers. You will lead projects end to end.\n\nAbout the role\nYou'll work with designers."
            ),
            found(None, None)
        );
        assert_eq!(read(""), found(None, None));
    }

    #[test]
    fn a_requirement_isnt_a_company() {
        for ad in [
            "We build payment rails.\n\n- Experience with Kafka is a plus\n- Kubernetes is a plus",
            "Python is a must for this role. Fluency in Bengali is a must.",
            "About 30% travel required.\nAbout Working Here\nAt Least 5 years, ideally more.",
            "Organization: Global Data Platform\nRole: You will own the ingest pipeline end to end",
        ] {
            assert_eq!(read(ad), found(None, None), "{ad}");
        }
    }

    #[test]
    fn a_line_above_the_title_is_a_company_only_at_the_top() {
        for top in [
            "Remote",
            "Engineering",
            "Dhaka, Bangladesh",
            "Back to jobs",
            "Open positions",
        ] {
            assert_eq!(
                read(&format!("{top}\nSenior Rust Engineer\n\nWe build.")),
                found(Some("Senior Rust Engineer"), None),
                "{top}"
            );
        }
        assert_eq!(
            read("Acme Corp\nShare\nShow more options\nSenior Software Engineer\n\nWe build."),
            found(Some("Senior Software Engineer"), None)
        );
    }

    #[test]
    fn markdown_and_what_a_page_adds_are_left_off() {
        assert_eq!(
            read("**Job Title:** Senior Rust Engineer\n**Company:** Cinder Labs"),
            found(Some("Senior Rust Engineer"), Some("Cinder Labs"))
        );
        for title in [
            "Senior Rust Engineer at Cinder Labs (Remote)",
            "Senior Rust Engineer at Cinder Labs | LinkedIn",
            "Senior Rust Engineer at Cinder Labs - Dhaka, Bangladesh",
        ] {
            assert_eq!(
                read(title),
                found(Some("Senior Rust Engineer"), Some("Cinder Labs")),
                "{title}"
            );
        }
    }

    #[test]
    fn a_line_with_a_role_word_isnt_always_a_title() {
        assert_eq!(
            read("Subject: Senior Engineer opportunity at Foo Bar"),
            found(None, None)
        );
        assert_eq!(
            read("Job Opening: Product Manager"),
            found(Some("Product Manager"), None)
        );
        assert_eq!(
            read("Lead the future of payments at Paylane"),
            found(None, None)
        );
        assert_eq!(
            read("🚀 We're hiring a Senior Rust Engineer 🦀 at Crabby!"),
            found(Some("Senior Rust Engineer"), None)
        );
    }

    #[test]
    fn a_role_in_a_sentence_is_read_without_praise_or_asides() {
        assert_eq!(
            read("We are seeking a highly motivated Senior Software Engineer to join us."),
            found(Some("Senior Software Engineer"), None)
        );
        assert_eq!(
            read("We're hiring a senior engineer — remote — for our platform."),
            found(Some("Senior Engineer"), None)
        );
        assert_eq!(
            read("Our clinics need a partner who understands them."),
            found(None, None)
        );
    }

    #[test]
    fn a_long_paste_is_read_from_its_start() {
        let ad = format!(
            "Senior Rust Engineer at Cinder Labs\n{}",
            "é".repeat(1_000_000)
        );
        assert_eq!(
            read(&ad),
            found(Some("Senior Rust Engineer"), Some("Cinder Labs"))
        );
    }

    #[test]
    fn a_role_is_title_cased_but_keeps_its_own_capitals() {
        assert_eq!(title_case("senior iOS engineer"), "Senior iOS Engineer");
        assert_eq!(
            title_case("head of engineering and operations"),
            "Head of Engineering and Operations"
        );
    }
}
