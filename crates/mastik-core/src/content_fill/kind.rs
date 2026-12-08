//! What a layer is filled with, and how its name and text say so.

use super::*;

/// What a layer is filled with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    FullName,
    FirstName,
    LastName,
    Email,
    Phone,
    JobTitle,
    Department,
    Username,
    Street,
    City,
    Postcode,
    Country,
    Address,
    Company,
    Product,
    Headline,
    Sentence,
    Paragraph,
    /// A short third-person bio of the record's person.
    Bio,
    /// A customer's testimonial, in the first person.
    Quote,
    Price,
    Number,
    Percent,
    Date,
    Time,
    /// A shape's picture: the record's initials or a pattern, never text.
    Avatar,
}

/// Each kind's key, in [`Kind`]'s declaration order, which [`Kind::ALL`] keeps.
pub const KIND_KEYS: [&str; 26] = [
    "full_name",
    "first_name",
    "last_name",
    "email",
    "phone",
    "job_title",
    "department",
    "username",
    "street",
    "city",
    "postcode",
    "country",
    "address",
    "company",
    "product",
    "headline",
    "sentence",
    "paragraph",
    "bio",
    "quote",
    "price",
    "number",
    "percent",
    "date",
    "time",
    "avatar",
];

/// The heading a kind is listed under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Person,
    Place,
    Company,
    Text,
    Numbers,
    Image,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Person => "Person",
            Group::Place => "Place",
            Group::Company => "Company",
            Group::Text => "Text",
            Group::Numbers => "Numbers and dates",
            Group::Image => "Image",
        }
    }
}

impl Kind {
    /// Every kind, in the order the kind list shows them, grouped.
    pub const ALL: [Kind; 26] = [
        Kind::FullName,
        Kind::FirstName,
        Kind::LastName,
        Kind::Email,
        Kind::Phone,
        Kind::JobTitle,
        Kind::Department,
        Kind::Username,
        Kind::Street,
        Kind::City,
        Kind::Postcode,
        Kind::Country,
        Kind::Address,
        Kind::Company,
        Kind::Product,
        Kind::Headline,
        Kind::Sentence,
        Kind::Paragraph,
        Kind::Bio,
        Kind::Quote,
        Kind::Price,
        Kind::Number,
        Kind::Percent,
        Kind::Date,
        Kind::Time,
        Kind::Avatar,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::FullName => "Full name",
            Kind::FirstName => "First name",
            Kind::LastName => "Last name",
            Kind::Email => "Email",
            Kind::Phone => "Phone",
            Kind::JobTitle => "Job title",
            Kind::Department => "Department",
            Kind::Username => "Username",
            Kind::Street => "Street address",
            Kind::City => "City",
            Kind::Postcode => "Postcode",
            Kind::Country => "Country",
            Kind::Address => "Full address",
            Kind::Company => "Company",
            Kind::Product => "Product",
            Kind::Headline => "Headline",
            Kind::Sentence => "Sentence",
            Kind::Paragraph => "Paragraph",
            Kind::Bio => "Bio",
            Kind::Quote => "Quote",
            Kind::Price => "Price",
            Kind::Number => "Number",
            Kind::Percent => "Percent",
            Kind::Date => "Date",
            Kind::Time => "Time",
            Kind::Avatar => "Avatar",
        }
    }

    /// How the verb and prefs spell it: its entry in [`KIND_KEYS`].
    pub fn key(self) -> &'static str {
        KIND_KEYS[self as usize]
    }

    pub fn from_key(key: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.key() == key)
    }

    pub fn group(self) -> Group {
        match self {
            Kind::FullName
            | Kind::FirstName
            | Kind::LastName
            | Kind::Email
            | Kind::Phone
            | Kind::JobTitle
            | Kind::Department
            | Kind::Username => Group::Person,
            Kind::Street | Kind::City | Kind::Postcode | Kind::Country | Kind::Address => {
                Group::Place
            }
            Kind::Company | Kind::Product => Group::Company,
            Kind::Headline | Kind::Sentence | Kind::Paragraph | Kind::Bio | Kind::Quote => {
                Group::Text
            }
            Kind::Price | Kind::Number | Kind::Percent | Kind::Date | Kind::Time => Group::Numbers,
            Kind::Avatar => Group::Image,
        }
    }

    /// Whether the kind writes text, as every kind but [`Kind::Avatar`] does.
    pub fn is_text(self) -> bool {
        self != Kind::Avatar
    }
}

/// The value a record's rows agree on that a kind is drawn from, so redrawing
/// one row of it redraws them together and its email still matches its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Entity {
    Person,
    Place,
    Firm,
}

pub(super) fn entity_of(kind: Kind) -> Option<Entity> {
    match kind {
        Kind::FullName
        | Kind::FirstName
        | Kind::LastName
        | Kind::Email
        | Kind::Username
        | Kind::Avatar => Some(Entity::Person),
        Kind::Street | Kind::City | Kind::Postcode | Kind::Address | Kind::Phone => {
            Some(Entity::Place)
        }
        Kind::Company => Some(Entity::Firm),
        _ => None,
    }
}

// --- reading a layer's kind ---------------------------------------------------

/// The words of a name, lowercased, digits and punctuation dropped.
pub(super) fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether `phrase`'s words appear in `ws`, consecutively.
fn has_phrase(ws: &[String], phrase: &str) -> bool {
    let p: Vec<&str> = phrase.split(' ').collect();
    ws.windows(p.len())
        .any(|w| w.iter().zip(&p).all(|(a, b)| a == b))
}

/// The phrases a text layer's name is read for, most specific first: *Job
/// title* is a job before *title* is a headline, *Company name* a company before
/// *name* is a person, *Street address* a street before *address* is a whole one.
const NAME_RULES: &[(Kind, &[&str])] = &[
    (
        Kind::Username,
        &[
            "username",
            "user name",
            "handle",
            "nickname",
            "benutzername",
            "usuario",
            "utente",
        ],
    ),
    (
        Kind::FirstName,
        &[
            "first name",
            "firstname",
            "given name",
            "forename",
            "vorname",
            "prénom",
            "prenom",
            "nombre de pila",
            "nome proprio",
            "primeiro nome",
            "voornaam",
        ],
    ),
    (
        Kind::LastName,
        &[
            "last name",
            "lastname",
            "surname",
            "family name",
            "nachname",
            "nom de famille",
            "apellido",
            "apellidos",
            "cognome",
            "sobrenome",
            "achternaam",
        ],
    ),
    (
        Kind::FullName,
        &[
            "full name",
            "fullname",
            "display name",
            "nombre completo",
            "nome completo",
            "nom complet",
            "volledige naam",
            "author",
            "autor",
            "auteur",
            "autore",
            "team member",
            "member",
        ],
    ),
    (
        Kind::Email,
        &["email", "e mail", "mail", "correo", "courriel"],
    ),
    (
        Kind::Phone,
        &[
            "phone",
            "telephone",
            "tel",
            "mobile",
            "cell phone",
            "cellphone",
            "telefon",
            "handy",
            "téléphone",
            "teléfono",
            "telefono",
            "telefone",
            "celular",
            "móvil",
            "cellulare",
            "telefoon",
            "mobiel",
        ],
    ),
    (
        Kind::JobTitle,
        &[
            "job",
            "job title",
            "role",
            "position",
            "occupation",
            "beruf",
            "rolle",
            "poste",
            "fonction",
            "métier",
            "puesto",
            "cargo",
            "ruolo",
            "professione",
            "função",
            "profissão",
            "functie",
            "beroep",
        ],
    ),
    (
        Kind::Department,
        &[
            "department",
            "dept",
            "team",
            "division",
            "abteilung",
            "département",
            "departamento",
            "reparto",
            "dipartimento",
            "setor",
            "afdeling",
        ],
    ),
    (
        Kind::Company,
        &[
            "company",
            "organization",
            "organisation",
            "org",
            "employer",
            "business",
            "firma",
            "unternehmen",
            "entreprise",
            "société",
            "empresa",
            "compañía",
            "azienda",
            "società",
            "bedrijf",
            "organisatie",
        ],
    ),
    (
        Kind::Price,
        &[
            "price", "cost", "amount", "total", "subtotal", "fee", "preis", "betrag", "prix",
            "montant", "precio", "importe", "prezzo", "importo", "preço", "valor", "prijs",
            "bedrag",
        ],
    ),
    (
        Kind::Product,
        &[
            "product", "app name", "produkt", "produit", "producto", "prodotto", "produto",
        ],
    ),
    (
        Kind::Street,
        &[
            "street", "straße", "strasse", "rue", "calle", "rua", "straat",
        ],
    ),
    (
        Kind::Address,
        &[
            "address",
            "adresse",
            "anschrift",
            "dirección",
            "direccion",
            "indirizzo",
            "endereço",
            "endereco",
            "adres",
        ],
    ),
    (
        Kind::Postcode,
        &[
            "zip",
            "zip code",
            "postcode",
            "postal code",
            "postal",
            "plz",
            "postleitzahl",
            "code postal",
            "código postal",
            "codice postale",
            "cep",
        ],
    ),
    (
        Kind::City,
        &[
            "city", "town", "location", "stadt", "ort", "ville", "ciudad", "città", "citta",
            "cidade", "stad", "plaats",
        ],
    ),
    (
        Kind::Country,
        &[
            "country", "land", "pays", "país", "pais", "paese", "nazione",
        ],
    ),
    (
        Kind::Percent,
        &[
            "percent",
            "percentage",
            "discount",
            "prozent",
            "pourcentage",
            "porcentaje",
            "percentuale",
            "porcentagem",
            "procent",
        ],
    ),
    (
        Kind::Time,
        &[
            "time", "hour", "uhrzeit", "zeit", "heure", "hora", "ora", "tijd",
        ],
    ),
    (
        Kind::Date,
        &[
            "date",
            "day",
            "datum",
            "fecha",
            "due",
            "deadline",
            "birthday",
            "born",
            "dob",
            "created",
            "updated",
            "joined",
            "published",
            "posted",
        ],
    ),
    (
        Kind::Number,
        &[
            "number",
            "count",
            "qty",
            "quantity",
            "views",
            "followers",
            "likes",
            "score",
            "anzahl",
            "número",
            "numero",
            "aantal",
        ],
    ),
    (
        Kind::Headline,
        &[
            "headline", "title", "hero", "titel", "titre", "título", "titolo",
        ],
    ),
    (
        Kind::Sentence,
        &[
            "subtitle",
            "subheading",
            "subhead",
            "tagline",
            "caption",
            "sentence",
            "summary",
            "teaser",
            "excerpt",
        ],
    ),
    (
        Kind::Bio,
        &[
            "bio",
            "biography",
            "about me",
            "biografie",
            "biographie",
            "biografía",
            "biografia",
        ],
    ),
    (
        Kind::Quote,
        &[
            "quote",
            "testimonial",
            "review",
            "zitat",
            "citation",
            "témoignage",
            "cita",
            "testimonio",
            "reseña",
            "citazione",
            "testimonianza",
            "recensione",
            "citação",
            "depoimento",
            "citaat",
            "recensie",
        ],
    ),
    (
        Kind::Paragraph,
        &[
            "paragraph",
            "body",
            "description",
            "copy",
            "about",
            "content",
            "lorem",
            "beschreibung",
            "texte",
            "descripción",
            "descrizione",
            "descrição",
            "beschrijving",
            "omschrijving",
        ],
    ),
    (
        Kind::FullName,
        &[
            "name", "nombre", "nom", "nome", "naam", "person", "contact", "customer",
        ],
    ),
];

/// The words that make a shape an avatar wherever they stand in its name.
const AVATAR_WORDS: &[&str] = &["avatar", "headshot", "pfp", "portrait"];

/// The words that make a shape an avatar only when every word of its name is
/// one of these or [`AVATAR_FILLER`]: *Profile picture* is one, *Profile header
/// bg* is not.
const AVATAR_WEAK: &[&str] = &["photo", "picture", "pic", "profile", "foto", "bild"];

/// The words an avatar's name may carry beside [`AVATAR_WEAK`].
const AVATAR_FILLER: &[&str] = &[
    "user", "author", "member", "person", "account", "image", "img",
];

/// A text layer's kind read from its name, or `None` when no rule matches.
pub fn kind_from_name(name: &str) -> Option<Kind> {
    let ws = words(name);
    NAME_RULES
        .iter()
        .find(|(_, phrases)| phrases.iter().any(|p| has_phrase(&ws, p)))
        .map(|(k, _)| *k)
}

/// Whether a shape's name makes it an avatar.
pub fn is_avatar_name(name: &str) -> bool {
    let ws = words(name);
    let is = |list: &[&str], w: &String| list.contains(&w.as_str());
    ws.iter().any(|w| is(AVATAR_WORDS, w))
        || (ws.iter().any(|w| is(AVATAR_WEAK, w))
            && ws
                .iter()
                .all(|w| is(AVATAR_WEAK, w) || is(AVATAR_FILLER, w)))
}

/// Whether a layer's name only repeats its text, as an importer names every
/// text layer. Such a name may be a placeholder's (*Name* in a card) or a
/// label's (*Email* over a field), so it is read with care.
pub(super) fn named_like_text(name: &str, content: &str) -> bool {
    let named = words(name);
    !named.is_empty() && named == words(content)
}

/// A text layer's kind: read from its name, then from its text. A name that
/// only repeats a text of three words or fewer is not read as a paragraph,
/// sentence, bio or quote: *About* in a nav bar and *Copy link* on a button are
/// labels, not body copy.
pub fn kind_of_text_layer(name: &str, content: &str) -> Option<Kind> {
    let long = |k: &Kind| {
        matches!(
            k,
            Kind::Paragraph | Kind::Sentence | Kind::Bio | Kind::Quote
        )
    };
    let short_label = named_like_text(name, content) && words(content).len() <= 3;
    kind_from_name(name)
        .filter(|k| !(short_label && long(k)))
        .or_else(|| kind_from_text(content))
}

static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^\s@]+@[^\s@]+$").unwrap());
static PRICE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:R\$|\p{Sc})\s?[+-]?\d[\d.,\s\u{A0}\u{202F}]*$|^[+-]?\d[\d.,\s\u{A0}\u{202F}]*\s?\p{Sc}$")
        .unwrap()
});
static PERCENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[+-]?\d[\d.,]*\s?\u{A0}?%$").unwrap());
/// A clock time: `:` between hours and minutes, or `.` only before an am/pm,
/// since `12.50` alone reads as a decimal. The hours and minutes are checked
/// apart ([`is_time`]).
static TIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(\d{1,2}):(\d{2})(\s?[AaPp]\.?[Mm]\.?)?$|^(\d{1,2})\.(\d{2})(\s?[AaPp]\.?[Mm]\.?)$",
    )
    .unwrap()
});
/// A count grouped in thousands by dots or spaces, `1.250.000` or `1 250 000`,
/// which [`PHONE`] would otherwise take. A three-digit lead reads as a phone.
static GROUPED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{1,2}(?:[. \u{A0}\u{202F}]\d{3}){2,}$").unwrap());
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\d{1,4}[./-]\d{1,2}[./-]\d{1,4}$|^\p{L}{3,9}\.? \d{1,2},? \d{4}$|^\d{1,2}\.? \p{L}{3,9}\.? \d{4}$",
    )
    .unwrap()
});
static PHONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\+?[\d\s().\-]{7,}$").unwrap());
static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[+-]?\d[\d.,\s]*$").unwrap());

/// Whether `t` is a clock time [`TIME`] matches whose hours and minutes are ones
/// a clock shows: up to 23 hours, or 12 with an am/pm, and up to 59 minutes.
fn is_time(t: &str) -> bool {
    let Some(c) = TIME.captures(t) else {
        return false;
    };
    let (h, m, ampm) = match c.get(1) {
        Some(h) => (h, c.get(2), c.get(3).is_some()),
        None => (c.get(4).expect("the second arm's hours"), c.get(5), true),
    };
    let (Ok(h), Some(Ok(m))) = (
        h.as_str().parse::<u32>(),
        m.map(|m| m.as_str().parse::<u32>()),
    ) else {
        return false;
    };
    m <= 59 && if ampm { (1..=12).contains(&h) } else { h <= 23 }
}

/// A text layer's kind read from what it says: `@` is an email, a currency an
/// amount, a run of digits a phone number. `None` when it reads as none of them.
pub fn kind_from_text(text: &str) -> Option<Kind> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if t.to_lowercase().starts_with("lorem ipsum") {
        return Some(Kind::Paragraph);
    }
    let digits = t.chars().filter(char::is_ascii_digit).count();
    if EMAIL.is_match(t) {
        Some(Kind::Email)
    } else if PRICE.is_match(t) {
        Some(Kind::Price)
    } else if PERCENT.is_match(t) {
        Some(Kind::Percent)
    } else if is_time(t) {
        Some(Kind::Time)
    } else if DATE.is_match(t) {
        Some(Kind::Date)
    } else if PHONE.is_match(t) && digits >= 7 && !GROUPED.is_match(t) {
        Some(Kind::Phone)
    } else if NUMBER.is_match(t) {
        Some(Kind::Number)
    } else {
        None
    }
}
