//! Drawing a record's values: its person, place and company, the text each
//! kind writes from them, and the fitting that redraws a value its box cannot
//! hold.

use super::*;

/// What the records drawn before take from each list, by the list's name, so a
/// later record passes over them while its list has others.
pub(super) type Taken = HashMap<&'static str, HashSet<String>>;

/// The entries a draw took, by list, for [`Taken`].
pub(super) type Picks = Vec<(&'static str, String)>;

/// `taken`'s entries of `list`, with those `picks` already holds.
fn taken_with(taken: &Taken, picks: &Picks, list: &str) -> HashSet<String> {
    let mut out = taken.get(list).cloned().unwrap_or_default();
    out.extend(
        picks
            .iter()
            .filter(|(l, _)| *l == list)
            .map(|(_, v)| v.clone()),
    );
    out
}

/// The letters `@` draws in a pattern: those a UK postcode's inward code uses.
const LETTERS: &[u8] = b"ABDEFGHJLNPQRSTUWXYZ";

/// A pattern filled: `#` a digit, `&` a digit but 0, `@` a capital, and a whole
/// `lo..hi` a number in that range at `lo`'s width.
fn fill_pattern(pattern: &str, rng: &mut Rng) -> String {
    if let Some((lo, hi)) = pattern.split_once("..")
        && let (Ok(a), Ok(b)) = (lo.parse::<u64>(), hi.parse::<u64>())
    {
        return format!("{:0width$}", rng.range(a, b), width = lo.len());
    }
    pattern
        .chars()
        .map(|c| match c {
            '#' => char::from(b'0' + rng.below(10) as u8),
            '&' => char::from(b'1' + rng.below(9) as u8),
            '@' => char::from(LETTERS[rng.below(LETTERS.len() as u64) as usize]),
            c => c,
        })
        .collect()
}

/// Whom a gendered entry agrees with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gender {
    Female,
    Male,
}

/// An entry written `masculine|feminine` in the form `gender` takes, or the
/// entry itself when it has one form. A person the locale gives no gender
/// takes the first.
fn gendered(entry: &str, gender: Option<Gender>) -> &str {
    match (entry.split_once('|'), gender) {
        (Some((_, f)), Some(Gender::Female)) => f,
        (Some((m, _)), _) => m,
        (None, _) => entry,
    }
}

/// `{key}` in `template` replaced by its value; an unknown key is left.
fn render(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (k, v) in values {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

/// A name folded to what an email address or handle holds: lowercase ASCII
/// letters and digits.
fn ascii_fold(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        let folded = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ą' | 'ă' => "a",
            'æ' => "ae",
            'ç' | 'ć' | 'č' => "c",
            'đ' | 'ď' => "d",
            'è' | 'é' | 'ê' | 'ë' | 'ę' | 'ě' => "e",
            'ğ' => "g",
            'ì' | 'í' | 'î' | 'ï' | 'ı' => "i",
            'ñ' | 'ń' | 'ň' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ő' => "o",
            'œ' => "oe",
            'ř' => "r",
            'ş' | 'ś' | 'š' | 'ș' => "s",
            'ț' | 'ţ' | 'ť' => "t",
            'ù' | 'ú' | 'û' | 'ü' | 'ů' | 'ű' => "u",
            'ý' | 'ÿ' => "y",
            'ž' | 'ź' | 'ż' => "z",
            'ß' => "ss",
            'ł' => "l",
            c if c.is_ascii_alphanumeric() => {
                out.push(c);
                continue;
            }
            _ => "",
        };
        out.push_str(folded);
    }
    out
}

/// `n` with the locale's thousands separator.
fn grouped(n: u64, sep: &str) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(c);
    }
    out
}

/// A record's person.
#[derive(Clone, Debug)]
struct Person {
    given: String,
    family: String,
    /// `None` where the locale lists its given names ungendered.
    gender: Option<Gender>,
    /// Which of the address forms its email takes.
    email_form: u64,
    /// Which of the handle forms its username takes.
    handle_form: u64,
    /// The two digits a handle may end in.
    handle_no: u64,
    /// The given and family names drawn from the locale, kept when a table
    /// names the person: an address or handle falls back to them for a part
    /// that folds to nothing (a name in a script `ascii_fold` drops).
    drawn: (String, String),
}

impl Person {
    /// A person whose given and family names no earlier record took, while the
    /// lists have others. A locale lists given names as `given-f` and `given-m`,
    /// or ungendered as `given`.
    fn draw(locale: &Locale, rng: &mut Rng, taken: &Taken) -> Self {
        let none = HashSet::new();
        let given_taken = taken.get("given").unwrap_or(&none);
        let (female, male) = (locale.list("given-f"), locale.list("given-m"));
        let (given, gender) = match female.is_empty() || male.is_empty() {
            true => (rng.pick_fresh(locale.list("given"), given_taken), None),
            false => match rng.chance(2) {
                true => (rng.pick_fresh(female, given_taken), Some(Gender::Female)),
                false => (rng.pick_fresh(male, given_taken), Some(Gender::Male)),
            },
        };
        let family = rng
            .pick_fresh(locale.list("family"), taken.get("family").unwrap_or(&none))
            .to_string();
        Person {
            given: given.to_string(),
            drawn: (given.to_string(), family.clone()),
            family,
            gender,
            email_form: rng.below(3),
            handle_form: rng.below(5),
            handle_no: rng.range(10, 99),
        }
    }

    /// The given and family names folded for an address or a handle, each part
    /// that folds to nothing taken from the drawn name instead.
    fn folded(&self) -> (String, String) {
        let fold = |name: &str, drawn: &str| match ascii_fold(name) {
            f if f.is_empty() && !name.is_empty() => ascii_fold(drawn),
            f => f,
        };
        (
            fold(&self.given, &self.drawn.0),
            fold(&self.family, &self.drawn.1),
        )
    }

    /// This person named `full` from a table: split on its last space into
    /// given and family names, a single word a given name. The gender is
    /// guessed only from the locale's given-name lists; else the drawn one,
    /// from the record's seed, stays.
    fn take_name(&mut self, locale: &Locale, full: &str) {
        let (given, family) = full.rsplit_once(' ').unwrap_or((full, ""));
        self.given = given.trim().to_string();
        self.family = family.trim().to_string();
        if self.family.is_empty() {
            // The forms that name the family would leave a stray dot.
            self.email_form = 2;
            self.handle_form = 4;
        }
        let first = self.given.split(' ').next().unwrap_or("");
        let listed = |list: &str| locale.list(list).iter().any(|g| g == first);
        if listed("given-f") && !listed("given-m") {
            self.gender = Some(Gender::Female);
        } else if listed("given-m") && !listed("given-f") {
            self.gender = Some(Gender::Male);
        }
    }

    fn picks(&self) -> Picks {
        vec![
            ("given", self.given.clone()),
            ("family", self.family.clone()),
        ]
    }

    fn full(&self) -> String {
        format!("{} {}", self.given, self.family)
            .trim_end()
            .to_string()
    }

    /// The first letter of the given name and of the family name's last word
    /// (*de Vries* → *V*).
    fn initials(&self) -> String {
        let first = |s: &str| {
            s.chars()
                .next()
                .map(|c| c.to_uppercase().collect::<String>())
        };
        let family = self.family.split(' ').next_back().unwrap_or("");
        [first(&self.given), first(family)]
            .into_iter()
            .flatten()
            .collect()
    }

    fn email(&self, domain: &str) -> String {
        let (given, family) = self.folded();
        let local = match self.email_form {
            0 => format!("{given}.{family}"),
            1 => format!("{}.{family}", given.chars().next().unwrap_or('x')),
            _ => given,
        };
        format!("{local}@{domain}")
    }

    fn username(&self) -> String {
        let (given, family) = self.folded();
        let initial = |s: &str| s.chars().next().unwrap_or('x');
        match self.handle_form {
            0 => format!("@{}{family}", initial(&given)),
            1 => format!("@{given}{family}"),
            2 => format!("@{given}.{family}"),
            3 => format!("@{given}_{}", initial(&family)),
            _ => format!("@{given}{}", self.handle_no),
        }
    }
}

/// A record's address.
#[derive(Clone, Debug)]
struct Place {
    /// Its row of the `cities` list, which [`Taken`] holds.
    row: String,
    street: String,
    unit: Option<String>,
    city: String,
    region: String,
    postcode: String,
    area: String,
    country: String,
}

impl Place {
    /// A place in a city no earlier record took, while the list has others.
    fn draw(locale: &Locale, rng: &mut Rng, taken: &Taken) -> Self {
        let none = HashSet::new();
        let row = rng
            .pick_fresh(locale.list("cities"), taken.get("cities").unwrap_or(&none))
            .to_string();
        let mut cols = row.split('|');
        let mut col = || cols.next().unwrap_or("").trim().to_string();
        let (city, region, code, area) = (col(), col(), col(), col());
        let house = locale.format("house");
        let house = fill_pattern(if house.is_empty() { "1..120" } else { house }, rng);
        let street = render(
            locale.format("street"),
            &[
                ("no", &house),
                ("street", rng.pick(locale.list("streets"))),
                ("suffix", rng.pick(locale.list("suffixes"))),
            ],
        );
        let unit = rng.chance(3).then(|| {
            let no = rng.range(1, 12).to_string();
            render(locale.format("unit"), &[("no2", &no)])
        });
        Place {
            row,
            street,
            unit,
            city,
            region,
            postcode: fill_pattern(&code, rng),
            area,
            country: locale.format("country").to_string(),
        }
    }

    fn picks(&self) -> Picks {
        vec![("cities", self.row.clone())]
    }

    fn address(&self, locale: &Locale) -> String {
        let street = match &self.unit {
            Some(u) => format!("{}, {u}", self.street),
            None => self.street.clone(),
        };
        render(
            locale.format("address"),
            &[
                ("street", &street),
                ("city", &self.city),
                ("region", &self.region),
                ("postcode", &self.postcode),
                ("country", &self.country),
            ],
        )
        .split('|')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
    }

    /// A number in the city's area. A format may list alternatives split by `|`,
    /// as a locale whose numbers reserved for fiction come in several blocks does.
    fn phone(&self, locale: &Locale, mobile: bool, rng: &mut Rng) -> String {
        let format = match mobile {
            true => locale.format("mobile"),
            false => locale.format("phone"),
        };
        let blocks: Vec<String> = format.split('|').map(str::to_string).collect();
        let pattern = rng.pick(&blocks).to_string();
        fill_pattern(&render(&pattern, &[("area", &self.area)]), rng)
    }
}

/// A company: its name, the legal form some records print, and its domain.
#[derive(Clone, Debug)]
pub(super) struct Firm {
    name: String,
    legal: Option<String>,
    pub(super) domain: String,
}

impl Firm {
    /// A company no earlier record named, after a few tries.
    pub(super) fn draw(locale: &Locale, rng: &mut Rng, taken: &Taken) -> Self {
        let named = |rng: &mut Rng| {
            format!(
                "{}{}",
                rng.pick(locale.list("company-a")),
                rng.pick(locale.list("company-b"))
            )
        };
        let mut name = named(rng);
        for _ in 0..8 {
            if !taken.get("firm").is_some_and(|t| t.contains(&name)) {
                break;
            }
            name = named(rng);
        }
        // One in three prints its legal form (*Northwind Inc.*).
        let forms: Vec<String> = locale
            .format("legal")
            .split('|')
            .map(str::to_string)
            .collect();
        let legal = rng
            .chance(3)
            .then(|| rng.pick(&forms).to_string())
            .filter(|l| !l.is_empty());
        let domain = format!("{}.{}", ascii_fold(&name), locale.format("tld"));
        Firm {
            name,
            legal,
            domain,
        }
    }

    fn picks(&self) -> Picks {
        vec![("firm", self.name.clone())]
    }

    fn label(&self) -> String {
        match &self.legal {
            Some(l) => format!("{} {l}", self.name),
            None => self.name.clone(),
        }
    }
}

fn product(locale: &Locale, rng: &mut Rng) -> String {
    format!(
        "{} {}",
        rng.pick(locale.list("product-a")),
        rng.pick(locale.list("product-b"))
    )
}

/// The domain every email takes when [`Options::example_emails`] is on: reserved
/// for examples, so no address a mockup shows can reach anyone.
const EXAMPLE_DOMAIN: &str = "example.com";

/// What a record's values are drawn from.
struct Drawn<'a> {
    locale: &'a Locale,
    person: Person,
    place: Place,
    firm: Firm,
    /// The company the whole fill's emails share when the record names none.
    domain: &'a str,
    /// Whether the record has a company row, whose domain its emails then take.
    own_firm: bool,
    /// Every email at [`EXAMPLE_DOMAIN`].
    example_emails: bool,
    /// What the records drawn before took, which a row's own draws pass over.
    taken: &'a Taken,
}

impl Drawn<'_> {
    fn domain(&self) -> &str {
        match (self.example_emails, self.own_firm) {
            (true, _) => EXAMPLE_DOMAIN,
            (false, true) => &self.firm.domain,
            (false, false) => self.domain,
        }
    }

    /// An entry of `list` that neither an earlier record nor this row took.
    fn fresh(&self, list: &'static str, rng: &mut Rng, picks: &mut Picks) -> String {
        let taken = taken_with(self.taken, picks, list);
        let entry = rng.pick_fresh(self.locale.list(list), &taken).to_string();
        picks.push((list, entry.clone()));
        entry
    }

    /// `fresh`'s entry in the form the record's person takes.
    fn fresh_gendered(&self, list: &'static str, rng: &mut Rng, picks: &mut Picks) -> String {
        let entry = self.fresh(list, rng, picks);
        gendered(&entry, self.person.gender).to_string()
    }

    /// A product no earlier record named, after a few tries.
    fn product(&self, rng: &mut Rng, picks: &mut Picks) -> String {
        let taken = taken_with(self.taken, picks, "product");
        let mut name = product(self.locale, rng);
        for _ in 0..8 {
            if !taken.contains(&name) {
                break;
            }
            name = product(self.locale, rng);
        }
        picks.push(("product", name.clone()));
        name
    }

    /// `template` with its slots filled from the record.
    fn slots(&self, template: &str, rng: &mut Rng) -> String {
        let product = product(self.locale, rng);
        render(
            template,
            &[
                ("company", &self.firm.name),
                ("product", &product),
                ("city", &self.place.city),
                ("first", &self.person.given),
            ],
        )
    }

    /// One sentence from the bank, its slots filled from the record.
    fn sentence(&self, rng: &mut Rng, picks: &mut Picks) -> String {
        let template = self.fresh("sentences", rng, picks);
        self.slots(&template, rng)
    }

    /// A text kind's value for the layer named `name`, whose words ask a phone
    /// for a mobile number and a date for a birthday or a past day. The list
    /// entries it takes are added to `picks`.
    fn text(&self, kind: Kind, name: &str, rng: &mut Rng, picks: &mut Picks) -> String {
        let l = self.locale;
        match kind {
            Kind::FullName => self.person.full(),
            Kind::FirstName => self.person.given.clone(),
            Kind::LastName => self.person.family.clone(),
            Kind::Email => self.person.email(self.domain()),
            Kind::Username => self.person.username(),
            Kind::Phone => self.place.phone(l, is_mobile(name), rng),
            Kind::JobTitle => self.fresh_gendered("jobs", rng, picks),
            // Departments repeat down a real list, so they are not kept apart.
            Kind::Department => rng.pick(l.list("departments")).to_string(),
            Kind::Street => self.place.street.clone(),
            Kind::City => self.place.city.clone(),
            Kind::Postcode => self.place.postcode.clone(),
            Kind::Country => self.place.country.clone(),
            Kind::Address => self.place.address(l),
            Kind::Company => self.firm.label(),
            Kind::Product => self.product(rng, picks),
            Kind::Headline => self.fresh("headlines", rng, picks),
            Kind::Sentence | Kind::Paragraph => self.sentence(rng, picks),
            Kind::Bio => {
                let template = self.fresh_gendered("bios", rng, picks);
                self.slots(&template, rng)
            }
            Kind::Quote => {
                let template = self.fresh_gendered("quotes", rng, picks);
                self.slots(&template, rng)
            }
            Kind::Price => {
                let whole = match rng.below(3) {
                    0 => rng.range(2, 99),
                    1 => rng.range(10, 999),
                    _ => rng.range(100, 4999),
                };
                let cents = if rng.chance(2) { "00" } else { "99" };
                let n = format!(
                    "{}{}{cents}",
                    grouped(whole, l.format("group")),
                    l.format("decimal")
                );
                render(l.format("price"), &[("n", &n)])
            }
            Kind::Number => {
                // As many one-digit as four-digit counts, as a page of counts has.
                let digits = rng.range(1, 4) as u32;
                let n = rng.range(10u64.pow(digits - 1), 10u64.pow(digits) - 1);
                grouped(n, l.format("group"))
            }
            Kind::Percent => render(l.format("percent"), &[("n", &rng.range(1, 99).to_string())]),
            Kind::Date => {
                let (from, to) = date_years(name);
                let (y, m, d) = (rng.range(from, to), rng.range(1, 12), rng.range(1, 28));
                let months = l.list("months");
                let mon = months.get(m as usize - 1).map_or("", String::as_str);
                render(
                    l.format("date"),
                    &[
                        ("d", &d.to_string()),
                        ("dd", &format!("{d:02}")),
                        ("mm", &format!("{m:02}")),
                        ("mon", mon),
                        ("yyyy", &y.to_string()),
                    ],
                )
            }
            Kind::Time => {
                let h = rng.range(7, 20);
                let m = rng.below(4) * 15;
                let h12 = if h > 12 { h - 12 } else { h };
                let ampm = if h >= 12 {
                    l.format("pm")
                } else {
                    l.format("am")
                };
                render(
                    l.format("time"),
                    &[
                        ("HH", &format!("{h:02}")),
                        ("h12", &h12.to_string()),
                        ("MM", &format!("{m:02}")),
                        ("ampm", ampm),
                    ],
                )
            }
            Kind::Avatar => String::new(),
        }
    }
}

// --- fitting ------------------------------------------------------------------

/// The room a text layer's box leaves.
#[derive(Clone, Copy, Debug)]
pub(super) enum Room {
    /// Auto width: the value takes its natural length.
    Free,
    /// One line of this width.
    Line(f64),
    /// Wraps and grows downward; a paragraph keeps about this many characters,
    /// the length it has now.
    Wrap(usize),
    /// A fixed box this wide and tall.
    Area(f64, f64),
}

/// The slack a measurement is allowed before a value counts as overflowing.
const FIT_SLACK: f64 = 0.5;

/// How many times a value is drawn before an overflow is accepted.
pub(super) const ATTEMPTS: u64 = 4;

/// `kind`'s text parts with `text` in place of its content, styled as the first
/// character was.
fn with_text<R>(
    kind: &NodeKind,
    text: &str,
    sizing: Option<TextSizing>,
    f: impl FnOnce(TextRef<'_>) -> R,
) -> Option<R> {
    let NodeKind::Text {
        content,
        style,
        spans,
        para_spans,
        paragraph,
        ..
    } = kind
    else {
        return None;
    };
    let base = TextRef::of(kind)?;
    let spans = spans.replaced(0, content.len(), text.len(), style);
    let para = para_spans.replaced(0, content.len(), text.len(), paragraph);
    let sizing = sizing.unwrap_or(*base.sizing);
    Some(f(TextRef {
        content: text,
        spans: &spans,
        para_spans: &para,
        sizing: &sizing,
        ..base
    }))
}

pub(super) fn room(kind: &NodeKind) -> Room {
    let NodeKind::Text {
        content, sizing, ..
    } = kind
    else {
        return Room::Free;
    };
    // One line's height in this style, against which a box is one line or more.
    let line = with_text(kind, "Xg", Some(TextSizing::Auto), |p| {
        crate::text::measure(p).height()
    })
    .unwrap_or(0.0);
    let height = |t: &str, w: f64| {
        with_text(kind, t, Some(TextSizing::AutoHeight(w)), |p| {
            crate::text::measure(p).height()
        })
        .unwrap_or(0.0)
    };
    match *sizing {
        TextSizing::Auto => Room::Free,
        TextSizing::AutoHeight(w) => {
            match content.contains('\n') || height(content, w) > line * 1.5 {
                true => Room::Wrap(content.chars().count()),
                false => Room::Line(w),
            }
        }
        TextSizing::Fixed(s) => match s.height >= line * 1.8 {
            true => Room::Area(s.width, s.height),
            false => Room::Line(s.width),
        },
    }
}

pub(super) fn fits(kind: &NodeKind, room: Room, text: &str) -> bool {
    match room {
        Room::Free | Room::Wrap(..) => true,
        Room::Line(w) => {
            !text.contains('\n')
                && with_text(kind, text, Some(TextSizing::Auto), |p| {
                    crate::text::content_widths(p).1
                })
                .is_some_and(|width| width <= w + FIT_SLACK)
        }
        Room::Area(w, h) => with_text(kind, text, Some(TextSizing::AutoHeight(w)), |p| {
            crate::text::measure(p).height()
        })
        .is_some_and(|height| height <= h + FIT_SLACK),
    }
}

pub(super) fn add_picks(taken: &mut Taken, picks: &Picks) {
    for (list, entry) in picks {
        taken.entry(list).or_default().insert(entry.clone());
    }
}

/// The values of the record whose rows are `members`, seeded by `seed`,
/// passing over what `taken` holds. Unless `redrawn`, every row draws as if it
/// had never been redrawn.
pub(super) fn draw_record(
    d: &Draw<'_>,
    rows: &[Row],
    members: &[usize],
    seed: u64,
    redrawn: bool,
    taken: &Taken,
) -> RecordDraw {
    let (doc, res, opts, locale) = (d.doc, d.res, d.opts, d.locale);
    let redraws = |id: NodeId| match redrawn {
        true => opts.redraws.get(&id).copied().unwrap_or(0),
        false => 0,
    };
    let uses = |e: Entity| {
        members
            .iter()
            .any(|i| rows[*i].kind.and_then(entity_of) == Some(e))
    };
    let salt = |e: Entity| -> u64 {
        members
            .iter()
            .filter(|i| rows[**i].kind.and_then(entity_of) == Some(e))
            .map(|i| redraws(rows[*i].node))
            .sum()
    };
    let rooms: Vec<Room> = members
        .iter()
        .map(|i| {
            doc.get(rows[*i].node)
                .map_or(Room::Free, |n| room(res.used_kind_of(n)))
        })
        .collect();
    let entity_rng =
        |e: Entity, attempt: u64| Rng::new(&[opts.seed, seed, e as u64 + 1, salt(e), attempt]);
    let mut drawn = Drawn {
        locale,
        person: Person::draw(locale, &mut entity_rng(Entity::Person, 0), taken),
        place: Place::draw(locale, &mut entity_rng(Entity::Place, 0), taken),
        firm: Firm::draw(locale, &mut entity_rng(Entity::Firm, 0), taken),
        domain: d.shared,
        own_firm: members.iter().any(|i| rows[*i].kind == Some(Kind::Company)),
        example_emails: opts.example_emails,
        taken,
    };
    // Each entity is redrawn until every row drawn from it fits its line.
    for e in [Entity::Firm, Entity::Person, Entity::Place] {
        for attempt in 0..ATTEMPTS {
            let mut rng = entity_rng(e, attempt);
            match e {
                Entity::Person => drawn.person = Person::draw(locale, &mut rng, taken),
                Entity::Place => drawn.place = Place::draw(locale, &mut rng, taken),
                Entity::Firm => drawn.firm = Firm::draw(locale, &mut rng, taken),
            }
            let all_fit = members.iter().zip(&rooms).all(|(i, room)| {
                let row = &rows[*i];
                match row.kind.filter(|k| entity_of(*k) == Some(e) && k.is_text()) {
                    Some(k) => doc.get(row.node).is_none_or(|n| {
                        // The stream and form the row's own draw below takes.
                        let mut rng = Rng::new(&[
                            opts.seed,
                            fnv1a(&format!("{:?}", row.node)),
                            redraws(row.node),
                            0,
                        ]);
                        let text = drawn.text(k, n.name(), &mut rng, &mut Picks::new());
                        fits(res.used_kind_of(n), *room, &for_room(text, *room))
                    }),
                    None => true,
                }
            });
            if all_fit {
                break;
            }
            if attempt + 1 == ATTEMPTS {
                let mut rng = entity_rng(e, 0);
                match e {
                    Entity::Person => drawn.person = Person::draw(locale, &mut rng, taken),
                    Entity::Place => drawn.place = Place::draw(locale, &mut rng, taken),
                    Entity::Firm => drawn.firm = Firm::draw(locale, &mut rng, taken),
                }
            }
        }
    }
    if let Some(full) = d.name {
        drawn.person.take_name(locale, full);
    }
    // The person always counts as taken; a place or company only where a row
    // shows it, so a list of names leaves the cities to the lists that show them.
    let mut picks = drawn.person.picks();
    if uses(Entity::Place) {
        picks.extend(drawn.place.picks());
    }
    if uses(Entity::Firm) {
        picks.extend(drawn.firm.picks());
    }
    let mut values = Vec::new();
    for (i, room) in members.iter().zip(rooms) {
        let row = &rows[*i];
        let Some(kind) = row.kind else { continue };
        let Some(node) = doc.get(row.node) else {
            continue;
        };
        let node_seed = fnv1a(&format!("{:?}", row.node));
        let (value, ok) = if kind == Kind::Avatar {
            match row.shape {
                true => (
                    Value::Avatar(Avatar {
                        name: drawn.person.full(),
                        initials: drawn.person.initials(),
                        style: opts
                            .styles
                            .get(&row.node)
                            .copied()
                            .unwrap_or_else(|| opts.avatars.unwrap_or_default()),
                    }),
                    true,
                ),
                false => (Value::Kept, true),
            }
        } else if row.shape {
            (Value::Kept, true)
        } else {
            let mut best: Option<(String, bool, Picks)> = None;
            for attempt in 0..ATTEMPTS {
                let mut rng = Rng::new(&[opts.seed, node_seed, redraws(row.node), attempt]);
                let mut trial = picks.clone();
                let text = match kind {
                    Kind::Paragraph => {
                        paragraph(&drawn, res.used_kind_of(node), room, &mut rng, &mut trial)
                    }
                    _ => for_room(drawn.text(kind, node.name(), &mut rng, &mut trial), room),
                };
                let ok = fits(res.used_kind_of(node), room, &text);
                if best.is_none() || ok {
                    best = Some((text, ok, trial));
                }
                // A value drawn from the record, or the locale's one country,
                // does not change with another try.
                if ok || entity_of(kind).is_some() || kind == Kind::Country {
                    break;
                }
            }
            let (text, ok, trial) = best.unwrap_or_default();
            picks = trial;
            (Value::Text(text), ok)
        };
        values.push((*i, value, ok));
    }
    RecordDraw { values, picks }
}

/// A paragraph for `room`: sentences added while a fixed box has space, up to
/// the length a growing box has now, or one where the width is the text's own.
fn paragraph(
    drawn: &Drawn<'_>,
    kind: &NodeKind,
    room: Room,
    rng: &mut Rng,
    picks: &mut Picks,
) -> String {
    let mut text = drawn.sentence(rng, picks);
    let mut used = HashSet::from([text.clone()]);
    for _ in 0..24 {
        let next = drawn.sentence(rng, picks);
        // The bank is spent: what is left repeats this paragraph.
        if !used.insert(next.clone()) {
            break;
        }
        let longer = format!("{text} {next}");
        match room {
            Room::Area(..) if fits(kind, room, &longer) => text = longer,
            Room::Wrap(chars) if text.chars().count() < chars => text = longer,
            _ => break,
        }
    }
    text
}

/// Whether a phone layer's name asks for a mobile number.
fn is_mobile(name: &str) -> bool {
    const MOBILE: [&str; 7] = [
        "mobile",
        "cell",
        "handy",
        "móvil",
        "cellulare",
        "celular",
        "mobiel",
    ];
    words(name).iter().any(|w| MOBILE.contains(&w.as_str()))
}

/// The years a date layer's name asks for: a birthday's decades back, a
/// creation or update's recent past, else the years around now.
fn date_years(name: &str) -> (u64, u64) {
    const BIRTH: [&str; 12] = [
        "birthday",
        "birth",
        "born",
        "dob",
        "geburtstag",
        "geburtsdatum",
        "naissance",
        "nacimiento",
        "nascita",
        "nascimento",
        "geboortedatum",
        "verjaardag",
    ];
    const PAST: [&str; 9] = [
        "created",
        "updated",
        "joined",
        "since",
        "published",
        "posted",
        "modified",
        "erstellt",
        "aktualisiert",
    ];
    let ws = words(name);
    let any = |list: &[&str]| list.iter().any(|w| ws.iter().any(|x| x == w));
    match () {
        _ if any(&BIRTH) => (1965, 2004),
        _ if any(&PAST) => (2022, 2025),
        _ => (2025, 2027),
    }
}

/// A value laid out for its room: a full address on one line reads with commas
/// where its lines broke.
fn for_room(text: String, room: Room) -> String {
    match room {
        Room::Line(_) if text.contains('\n') => text.replace('\n', ", "),
        _ => text,
    }
}

/// A sample of `kind` in `locale`, for the kind list's faint tail.
pub fn sample(kind: Kind, locale: &str) -> String {
    let Some(locale) = locale_for(locale) else {
        return String::new();
    };
    let mut rng = Rng::new(&[1, kind as u64]);
    let taken = Taken::new();
    let shared = Firm::draw(locale, &mut rng, &taken);
    let drawn = Drawn {
        locale,
        person: Person::draw(locale, &mut rng, &taken),
        place: Place::draw(locale, &mut rng, &taken),
        firm: Firm::draw(locale, &mut rng, &taken),
        domain: &shared.domain,
        own_firm: false,
        example_emails: false,
        taken: &taken,
    };
    match kind {
        Kind::Avatar => drawn.person.initials(),
        Kind::Address => drawn.place.address(locale).replace('\n', ", "),
        _ => drawn.text(kind, "", &mut rng, &mut Picks::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every letter of every name and company word a locale ships folds to at
    /// least one ASCII letter, so an email or handle spells the whole name.
    ///
    /// flip: `ascii_fold` without its `ş` arm → fails at `Ayşe` in de.
    #[test]
    fn every_shipped_name_folds_letter_for_letter() {
        for locale in locales() {
            for list in ["given-f", "given-m", "family", "company-a", "company-b"] {
                for entry in locale.list(list) {
                    for c in entry.chars().filter(|c| c.is_alphabetic()) {
                        assert!(
                            !ascii_fold(&c.to_string()).is_empty(),
                            "{}: {entry} folds away {c}",
                            locale.tag
                        );
                    }
                }
            }
        }
        assert_eq!(ascii_fold("Ayşe Şahin"), "aysesahin");
        assert_eq!(ascii_fold("Petrović"), "petrovic");
    }
}
