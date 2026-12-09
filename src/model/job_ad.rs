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
const COMPANY_LABELS: [&str; 5] = [
    "company name",
    "company",
    "employer",
    "organization",
    "organisation",
];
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
/// Words a heading has that a company's name doesn't.
const HEADING_WORDS: [&str; 12] = [
    "about",
    "apply",
    "description",
    "details",
    "job",
    "overview",
    "posting",
    "requirements",
    "responsibilities",
    "role",
    "summary",
    "position",
];
/// What "About …" is followed by when it isn't a company.
const NOT_COMPANIES: [&str; 8] = ["the", "this", "our", "us", "you", "your", "we", "it"];
/// Joins a title to its company: "Senior Engineer at Cinder Labs".
const AT: [&str; 2] = [" at ", " @ "];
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
/// How a sentence comes to the role it's hiring for.
const HIRING: [&str; 7] = [
    "hiring",
    "looking for",
    "seeking",
    "searching for",
    "recruiting",
    "need",
    "needs",
];
/// Words that end a role named in a sentence: "an engineer to lead…".
const ROLE_ENDS: [&str; 10] = [
    "to", "for", "who", "with", "that", "in", "on", "at", "and", "based",
];
/// Words left lowercase inside a title.
const SMALL_WORDS: [&str; 10] = ["a", "an", "and", "at", "for", "in", "of", "on", "or", "the"];
/// Only the top of an ad is read: what it is comes first.
const LINES_READ: usize = 60;
/// Lines at the top that may be a title, before the ad starts.
const HEADER_LINES: usize = 4;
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
        let lines: Vec<&str> = description
            .lines()
            .map(|line| line.trim().trim_start_matches(['#', '*', '-', '•']).trim())
            .map(|line| line.trim_matches('*').trim())
            .filter(|line| !line.is_empty())
            .take(LINES_READ)
            .collect();
        let header = header(&lines);
        let role = labelled(&lines, &ROLE_LABELS)
            .or_else(|| header.role.clone())
            .or_else(|| hiring(&lines));
        let company = labelled(&lines, &COMPANY_LABELS)
            .or(header.company)
            .or_else(|| about(&lines))
            .or_else(|| company_is(&lines));
        Self {
            role: role.filter(|role| role.chars().count() <= FIELD_LENGTH),
            company: company.filter(|company| company.chars().count() <= FIELD_LENGTH),
        }
    }
}

/// "Company: Cinder Labs".
fn labelled(lines: &[&str], labels: &[&str]) -> Option<String> {
    lines.iter().find_map(|line| {
        let (label, value) = line.split_once(':')?;
        let label = label.trim().to_ascii_lowercase();
        let value = value.trim();
        (labels.contains(&label.as_str()) && !value.is_empty()).then(|| value.to_owned())
    })
}

/// A title among the ad's first lines, with the company after " at ", or
/// on the line above it as LinkedIn's are copied.
fn header(lines: &[&str]) -> JobAd {
    let mut found = JobAd::default();
    for (index, line) in lines.iter().take(HEADER_LINES).enumerate() {
        if is_prose(line) {
            break;
        }
        if !has_role_word(line) {
            continue;
        }
        let (role, company) = match AT.iter().find_map(|at| line.split_once(at)) {
            Some((role, company)) if is_name(company.trim()) => (role, Some(company.trim())),
            _ => (*line, None),
        };
        found.role = Some(role.trim().to_owned());
        found.company = company
            .or_else(|| {
                let above = *lines.get(index.checked_sub(1)?)?;
                is_name(above).then_some(above)
            })
            .map(str::to_owned);
        break;
    }
    found
}

/// "About Cinder Labs", as a heading.
fn about(lines: &[&str]) -> Option<String> {
    lines.iter().find_map(|line| {
        let name = line
            .strip_prefix("About ")?
            .trim_end_matches([':', '?', '!', '.'])
            .trim();
        let first = name.split_whitespace().next()?.to_ascii_lowercase();
        (!NOT_COMPANIES.contains(&first.as_str())
            && name.split_whitespace().count() <= NAME_WORDS
            && starts_capitalised(name))
        .then(|| name.to_owned())
    })
}

/// "Cinder Labs is a…" or "At Cinder Labs, we…", at the start of a
/// sentence.
fn company_is(lines: &[&str]) -> Option<String> {
    lines
        .iter()
        .flat_map(|line| sentences(line))
        .find_map(|sentence| {
            let name = match sentence.strip_prefix("At ") {
                Some(rest) => rest.split_once(", ")?.0,
                None => COMPANY_IS
                    .iter()
                    .find_map(|is| sentence.split_once(is))
                    .map(|(name, _)| name)?,
            };
            let first = name.split_whitespace().next()?.to_ascii_lowercase();
            (is_name(name) && !NOT_COMPANIES.contains(&first.as_str())).then(|| name.to_owned())
        })
}

/// "We're hiring a senior Android engineer.", read up to the words that
/// end a role.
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
            let phrase = rest
                .split([',', ';', ':', '(', ')', '!'])
                .next()?
                .split_whitespace()
                .take_while(|word| !ROLE_ENDS.contains(&word.to_ascii_lowercase().as_str()))
                .take(TITLE_WORDS)
                .collect::<Vec<_>>()
                .join(" ");
            has_role_word(&phrase).then(|| title_case(phrase.trim_end_matches('.')))
        })
}

fn sentences(line: &str) -> impl Iterator<Item = &str> {
    line.split(". ").map(str::trim)
}

/// A line that reads as a sentence, which a title or a name isn't.
fn is_prose(line: &str) -> bool {
    line.ends_with('.') || line.split_whitespace().count() > TITLE_WORDS
}

/// A short capitalised name, with no word of a heading or a role in it.
fn is_name(text: &str) -> bool {
    let words = text.split_whitespace().count();
    (1..=NAME_WORDS).contains(&words)
        && starts_capitalised(text)
        && !text.ends_with('.')
        && !has_role_word(text)
        && !words_of(text).any(|word| HEADING_WORDS.contains(&word.as_str()))
}

fn starts_capitalised(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|first| first.is_uppercase() || first.is_ascii_digit())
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
    fn a_role_is_title_cased_but_keeps_its_own_capitals() {
        assert_eq!(title_case("senior iOS engineer"), "Senior iOS Engineer");
        assert_eq!(
            title_case("head of engineering and operations"),
            "Head of Engineering and Operations"
        );
    }
}
