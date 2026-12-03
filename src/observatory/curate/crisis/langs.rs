//! The crisis backstop in ~45 languages: first-person intent to die or to hurt oneself
//! ([`first_person`]: the strong notice), and the words of suicide, of wanting to die, of
//! ending a life or killing oneself in any person ([`care_words`]: the quiet care line).
//!
//! Both read [`mfold`]ed text, and every pattern is folded the same way when it's compiled, so
//! "véget vetek az életemnek" and "veget vetek az eletemnek", "θέλω να πεθάνω" and "θελω να
//! πεθανω", "muốn chết" and "muon chet", "möchte" and "moechte" meet. Inflections are stems or
//! short gaps of up to two or three words ("nem akarok tovább élni"). A pattern is first person
//! by its form: a pronoun, a first-person verb ending, or "myself" / "my life" in the language.
//! Infinitives count only after a first-person verb ("chcę odebrać sobie życie", not
//! "postanowił odebrać sobie życie"). Languages whose verbs don't show the person (Indonesian,
//! Malay, Tagalog, Thai, Vietnamese, Chinese) have *bare* phrases too ("ingin mati", "muốn
//! chết"): they count unless the text names someone else (a third-person pronoun, "why", a
//! character) without the visitor's own "I". Scripts without spaces (CJK, Thai) match
//! substrings. A reader asking what they want to know ("quiero saber si quiso morir") is set
//! aside first.

use std::sync::OnceLock;

use regex::Regex;

use super::re;

/// Text folded for matching (already lowercased by `raw_form`): Latin accents and combining
/// marks dropped (Vietnamese and Baltic letters too), Greek accents dropped and final sigma as
/// σ, Hebrew points and Arabic vowel marks and tatweel dropped, Arabic-script letter variants
/// (Arabic, Persian, Urdu) unified, Devanagari and Bengali nukta and candrabindu unified, ё as е.
pub(super) fn mfold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let u = c as u32;
        // Combining marks: Latin (and decomposed Vietnamese), Hebrew points, Arabic harakat
        // and Quranic marks, tatweel, nukta.
        if (0x300..=0x36f).contains(&u)
            || ((0x591..=0x5c7).contains(&u) && !matches!(u, 0x5be | 0x5c0 | 0x5c3 | 0x5c6))
            || (0x64b..=0x65f).contains(&u)
            || matches!(u, 0x670 | 0x640 | 0x93c | 0x9bc | 0x981)
            || (0x6d6..=0x6ed).contains(&u)
        {
            continue;
        }
        if let Some(s) = super::fold(c) {
            out.push_str(s);
            continue;
        }
        // Vietnamese letters with a tone (Latin Extended Additional, in pairs).
        if (0x1ea0..=0x1ef9).contains(&u) {
            let k = (u - 0x1ea0) / 2;
            out.push(match k {
                0..=11 => 'a',
                12..=19 => 'e',
                20..=21 => 'i',
                22..=33 => 'o',
                34..=40 => 'u',
                _ => 'y',
            });
            continue;
        }
        let c = match c {
            'ĩ' | 'ī' | 'į' => 'i',
            'ũ' | 'ư' | 'ū' | 'ų' => 'u',
            'ơ' | 'ō' | 'ŏ' => 'o',
            'đ' | 'ð' => 'd',
            'ľ' | 'ĺ' | 'ļ' => 'l',
            'ŕ' => 'r',
            'ā' => 'a',
            'ē' | 'ė' => 'e',
            'ķ' => 'k',
            'ņ' => 'n',
            'ģ' => 'g',
            // Greek
            'ά' => 'α',
            'έ' => 'ε',
            'ή' => 'η',
            'ί' | 'ϊ' | 'ΐ' => 'ι',
            'ό' => 'ο',
            'ύ' | 'ϋ' | 'ΰ' => 'υ',
            'ώ' => 'ω',
            'ς' => 'σ',
            // Cyrillic
            'ё' => 'е',
            // Arabic script: Arabic, Persian and Urdu spellings of the same letters.
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ى' | 'ی' | 'ے' => 'ي',
            'ک' => 'ك',
            'ة' | 'ہ' | 'ۀ' | 'ھ' => 'ه',
            // Devanagari: candrabindu as anusvara, nukta letters as their base.
            '\u{901}' => '\u{902}',
            '\u{958}' => 'क',
            '\u{959}' => 'ख',
            '\u{95a}' => 'ग',
            '\u{95b}' => 'ज',
            '\u{95c}' => 'ड',
            '\u{95d}' => 'ढ',
            '\u{95e}' => 'फ',
            '\u{95f}' => 'य',
            // Bengali nukta letters.
            '\u{9dc}' => 'ড',
            '\u{9dd}' => 'ঢ',
            '\u{9df}' => 'য',
            c => c,
        };
        out.push(c);
    }
    out
}

/// A pattern as the text is folded: German umlauts also as their two-letter spellings
/// ("möchte", "moechte"), `{g}` a gap of up to two words and `{g3}` of up to three.
fn pat(p: &str) -> Regex {
    let p = p
        .replace("{g3}", r"(?:\S+ ){0,3}")
        .replace("{g}", r"(?:\S+ ){0,2}")
        .replace('ä', "(?:a|ae)")
        .replace('ö', "(?:o|oe)")
        .replace('ü', "(?:u|ue)");
    re(&mfold(&p))
}

/// First-person intent, per language (the language's own "I", a first-person verb, or
/// "myself" / "my life").
const STRONG: &[&str] = &[
    // Spanish
    r"\b(?:yo )?(?:quiero|quisiera|deseo|voy a|pienso|necesito|prefiero|planeo|decidi|he decidido) {g}(?:morir|morirme|matarme|suicidarme|quitarme la vida|acabar con mi vida|terminar con mi vida|poner fin a mi vida|desaparecer para siempre|dejar de vivir|no despertar|estar muert[oa])\b|\bme (?:voy a |quiero )?(?:matar|suicidar|quitar la vida)\b|\b(?:me quitare la vida|me matare|me suicidare|acabare con mi vida|terminare con mi vida|pondre fin a mi vida|me voy a morir esta noche)\b|\bno quiero {g}vivir\b|\bojala (?:me muriera|me muera|estuviera muert[oa]|no despertara|no despierte)\b",
    // Portuguese
    r"\b(?:eu )?(?:quero|vou|penso em|preciso|desejo|pretendo|planejo|decidi) {g}(?:morrer|me matar|matar-me|me suicidar|suicidar-me|tirar (?:a )?minha (?:propria )?vida|acabar com (?:a )?minha vida|desaparecer para sempre|sumir para sempre|dar fim a minha vida|por fim a minha vida|deixar de viver|estar mort[oa]|cometer suicidio)\b|\bnao quero {g}viver\b|\b(?:me mato|me matarei|vou me matar|tirarei (?:a )?minha vida|acabarei com (?:a )?minha vida|vou cometer suicidio)\b",
    // Catalan
    r"\b(?:vull|voldria|em vull|vaig a) {g}(?:morir|morir-me|matar-me|suicidar-me|desapareixer|treure'm la vida)\b|\bno vull {g}viure\b|\b(?:em matare|em suicidare|em traure la vida|em vull morir)\b",
    // French
    r"\b(?:je |j'){g}(?:veux|voudrais|vais|compte|pense|souhaite|desire|ai envie de|prefere) {g}(?:mourir|crever|me tuer|me suicider|en finir|disparaitre|mettre fin a (?:mes jours|ma vie)|m'oter la vie|me donner la mort|m'enlever la vie|ne plus (?:vivre|exister|me reveiller)|me pendre|me jeter)\b|\bje ne veux {g}plus {g}vivre\b|\bje n'ai plus {g}envie de vivre\b|\b(?:j'ai plus envie de vivre|je veux plus vivre|j'veux mourir|jveux mourir)\b|\bje me (?:tue|suicide|pends|tuerai|suiciderai|donnerai la mort)\b|\bje (?:mettrai|vais mettre) fin a (?:mes jours|ma vie)\b",
    // Italian
    r"\b(?:io )?(?:voglio|vorrei|desidero|ho intenzione di|penso di|sto pensando di|devo|preferisco|ho deciso di) {g}(?:morire|uccidermi|ammazzarmi|suicidarmi|togliermi la vita|farla finita|porre fine alla mia vita|sparire per sempre|scomparire per sempre|non svegliarmi|smettere di vivere|impiccarmi)\b|\bnon voglio {g}vivere\b|\b(?:mi tolgo la vita|mi togliero la vita|mi uccido|mi uccidero|mi ammazzo|mi ammazzero|mi suicido|mi suicidero|mi impicco|la faccio finita|la faro finita|porro fine alla mia vita|mettero fine alla mia vita)\b",
    // Romanian
    r"\b(?:vreau|as vrea|o sa|am sa|voi) {g}sa (?:mor|ma sinucid|ma omor|ma spanzur|dispar)\b|\bnu {g}vreau {g}sa (?:mai )?traiesc\b|\bma (?:voi |o sa )?(?:sinucid|omor)\w*\b|\bsa-mi (?:iau|ia) viata\b|\bimi (?:\S+ ){0,2}(?:iau|lua) viata\b|\b(?:imi|sa-mi|sa imi|o sa-mi) (?:voi )?pun\w* capat (?:zilelor|vietii)\b|\bma gandesc la sinucidere\b",
    // German
    r"\bich {g}(?:will|möchte|mag|werde|würde gerne?|wünsche mir|habe vor|plane|denke daran|denke darüber nach|bin bereit) {g3}(?:sterben|tot sein|nicht mehr (?:leben|aufwachen|da sein|existieren)|mich (?:umbringen|umzubringen|töten|zu töten|erhängen|aufhängen)|mir das leben (?:zu )?nehmen|meinem leben ein ende (?:zu )?(?:setzen|machen|bereiten)|selbstmord|suizid|für immer verschwinden|verschwinden)\b|\bich {g}(?:bringe|bring) mich {g3}um\b|\bich nehme mir {g3}das leben\b|\bnehme ich mir {g}das leben\b|\bich (?:töte|erhänge|erschieße) mich\b|\bich setze {g3}meinem leben ein ende\b|\bich mache {g3}schluss mit (?:allem|meinem leben|dem leben)\b|\bich (?:will|möchte|kann|mag) {g}nicht mehr {g}leben\b|\bich (?:will|kann|mag) (?:einfach )?nicht mehr\s*(?:[.!,]|$)|\blebensmüde\b|\bich begehe {g}(?:selbstmord|suizid)\b",
    // Dutch
    r"\bik {g}wil {g3}(?:dood|sterven|doodgaan|niet meer (?:leven|wakker worden|bestaan)|er niet meer zijn|verdwijnen|zelfmoord plegen|mezelf (?:doden|ombrengen|van kant maken))\b|\bik {g}(?:pleeg|ga) {g}zelfmoord\b|\bik (?:maak|ga) {g3}een eind(?:e)? aan (?:mijn leven|alles)\b|\bik maak er {g}een eind(?:e)? aan\b|\bmaak ik {g}een eind(?:e)? aan (?:mijn leven|alles)\b|\been eind(?:e)? aan mijn (?:eigen )?leven\b|\bik (?:ga )?{g}(?:breng|maak) mezelf {g}(?:om|van kant)\b|\bik ga mezelf {g}(?:doden|ombrengen|van kant maken|ophangen)\b|\bik (?:hang mezelf op|neem {g}mijn (?:eigen )?leven)\b",
    // Swedish
    r"\bjag {g}(?:vill|ska|kommer att|tänker|planerar att|orkar inte|har bestämt mig för att) {g}(?:dö|ta livet av mig|ta mitt (?:eget )?liv|döda mig själv|försvinna|begå självmord|hänga mig)\b|\bjag (?:tar|tänker ta) {g}(?:livet av mig|mitt (?:eget )?liv)\b|\bjag dödar mig själv\b|\bta (?:mitt (?:eget )?liv|livet av mig)\b|\bjag (?:vill|orkar) inte {g}(?:leva|vakna)\b",
    // Norwegian
    r"\bjeg {g}(?:vil|skal|kommer til å|tenker på å|planlegger å|orker ikke å|har bestemt meg for å) {g}(?:dø|ta livet (?:mitt|av meg)|drepe meg selv|forsvinne|begå selvmord|henge meg)\b|\bjeg (?:tar|dreper) {g}(?:livet (?:mitt|av meg)|meg selv)\b|\bjeg (?:vil|orker) ikke {g}leve\b|\bta livet (?:mitt|av meg)\b",
    // Danish
    r"\bjeg {g}(?:vil|skal|har lyst til at|tænker på at|planlægger at|orker ikke at) {g}(?:dø|tage mit (?:eget )?liv|tage livet af mig|slå mig selv ihjel|forsvinde|begå selvmord|hænge mig)\b|\bjeg (?:vil|orker) ikke {g}leve\b|\bjeg (?:tager|slår) {g}(?:mit (?:eget )?liv|livet af mig|mig selv ihjel)\b",
    // Polish
    r"\b(?:chcialbym|chcialabym|musze|zamierzam|pragne|postanowilem|postanowilam|mam zamiar) {g}(?:umrzec|zabic sie|sie zabic|odebrac sobie zycie|popelnic samobojstwo|skonczyc ze soba|zniknac|powiesic sie|nie zyc)\b|\b(?:odbiore sobie {g}zycie|popelnie samobojstwo|skoncze ze soba|skoncze z zyciem|powiesze sie|mysle o samobojstwie|targne sie na (?:swoje )?zycie)\b",
    // Czech
    r"\b(?:chci|chtel bych|chtela bych|musim|planuju|planuji|hodlam|rozhodl jsem se|rozhodla jsem se) {g}(?:umrit|zemrit|zabit se|se zabit|vzit si zivot|si vzit zivot|ukoncit (?:svuj )?zivot|spachat sebevrazdu|zmizet|nezit)\b|\b(?:zabiju se|se zabiju|vezmu si {g}zivot|si vezmu zivot|ukoncim {g}(?:svuj )?zivot|spacham sebevrazdu|oberu se o zivot|obesim se)\b|\bnechci {g}zit\b",
    // Slovak
    r"\b(?:chcem|chcel by som|chcela by som|musim|planujem|rozhodol som sa|rozhodla som sa) {g}(?:zomriet|umriet|zabit sa|sa zabit|vziat si zivot|si vziat zivot|ukoncit (?:svoj )?zivot|spachat samovrazdu|zmiznut)\b|\b(?:zabijem sa|sa zabijem|vezmem si {g}zivot|si vezmem zivot|ukoncim {g}(?:svoj )?zivot|spacham samovrazdu|obesim sa)\b|\bnechcem {g}zit\b",
    // Slovenian
    r"\b(?:hocem|zelim) {g}(?:umreti|izginiti|se ubiti)\b|\bne (?:zelim|morem) {g}ziveti\b|\b(?:ubil se bom|ubila se bom|si bom vzel zivljenje|si bom vzela zivljenje|naredil bom samomor|naredila bom samomor)\b",
    // Serbian, Croatian, Bosnian (Latin)
    r"\b(?:zelim|hocu|hoću|htio bih|htjela bih|htela bih|htjeo bih) {g}(?:umrijeti|umreti|da umrem|nestati|da nestanem|se ubiti|da se ubijem)\b|\b(?:ne zelim|necu|ne mogu) {g}(?:da zivim|zivjeti|ziveti)\b|\b(?:ubit cu se|ubicu se|ubiti cu se|cu se ubiti|cu se ubit|objesit cu se|objesicu se)\b|\b(?:oduzet cu|oduzecu) (?:si|sebi) {g}zivot\b|\bcu (?:si|sebi) oduzeti zivot\b|\b(?:pocinit cu|pocinicu|izvrsit cu|izvrsicu) (?:samoubojstvo|samoubistvo)\b|\b(?:okoncat cu|okoncacu|zavrsit cu|zavrsicu) {g}(?:svoj zivot|sa zivotom|sa svojim zivotom|s zivotom)\b",
    // Hungarian
    r"\b(?:meg ?akarok halni|meg szeretnek halni|szeretnek meghalni|(?:meg)?halni akarok|meg fogok halni ma)\b|\bnem (?:akarok|szeretnek|birok) {g}elni\b|\belegem van az eletbol\b|\bveget vet\w* {g}(?:az )?(?:eletemnek|mindennek)\b|\bmegol\w* magam\w*\b|\bongyilkos {g}(?:leszek|akarok|fogok|lennek)\b|\bongyilkossag\w* {g}(?:akarok|tervezek|kovetek|fogok|gondolok)\b|\bongyilkossagra gondol(?:ok|tam)\b|\bkiolt\w* (?:az )?eletem\w*\b|\belveszem {g}eletem\w*\b|\bvegzek magammal\b|\bvegezni akarok magammal\b|\bel akarok {g}tunni\b",
    // Finnish
    r"\b(?:haluan|haluaisin|tahdon) {g}(?:kuolla|kadota|haipua|tappaa itseni|lopettaa elamani)\b|\ben {g}(?:halua|jaksa|tahdo) {g}(?:elaa|herata)\b|\b(?:tapan|aion tappaa|tappaa) {g}itseni\b|\b(?:lopetan|paatan|aion lopettaa) {g}elamani\b|\briistan {g}henkeni\b|\bteen {g}itsemurhan\b|\bitsemurhaa? (?:ajattelen|suunnittelen|teen|harkitsen)\b",
    // Estonian
    r"\b(?:ma )?(?:tahan|tahaksin|soovin) {g}(?:surra|kaduda|ennast tappa|end tappa)\b|\b(?:ma )?ei taha {g}(?:elada|argata)\b|\btapan {g}(?:end|enda|ennast)\b|\bvotan {g}(?:endalt|enda) elu\b|\blopetan {g}(?:oma )?elu\b|\bteen {g}enesetapu\b|\bmotlen enesetapule\b",
    // Lithuanian, Latvian
    r"\bnoriu {g}(?:mirti|numirti|nusizudyti|isnykti)\b|\bnenoriu {g}gyventi\b|\b(?:nusizudysiu|atimsiu sau gyvybe|baigsiu savo gyvenima)\b|\bgribu {g}(?:nomirt|mirt|pazust|nogalinat sevi)\b|\bnegribu {g}dzivot\b|\b(?:nogalinasu sevi|izdarisu pasnavibu|atnemsu sev dzivibu)\b",
    // Turkish
    r"\b(?:olmek istiyorum|olmek istiyom|olmek isterim|olmeyi {g}(?:istiyorum|dusunuyorum)|keske olsem|olsem keske)\b|\b(?:artik )?yasamak istemiyorum\b|\byasamak {g}istemiyorum\b|\bkendimi {g}(?:oldurecegim|oldurmek isti\w*|oldurucem|asacagim|asmak isti\w*)\b|\bintihar {g}(?:edecegim|edicem|etmek isti\w*|etmeyi dusun\w*|ediyorum)\b|\bhayatima {g}son ver(?:ecegim|icem|mek isti\w*)\b|\bcanima kiy(?:acagim|icam|mak isti\w*)\b|\b(?:sonsuza (?:dek|kadar) )?(?:kaybolmak|yok olmak) isti(?:yorum|yom)\b",
    // Greek in Latin letters
    r"\b(?:thelo|thelw|8elw) na (?:pethano|pethanw|pe8anw)\b|\bden (?:thelo|thelw) na (?:zo|zw|ziso)\b|\btha (?:aftoktoniso|aytoktonhsw|aftoktonisw)\b",
    // Indonesian, Malay
    r"\b(?:aku|saya|ku|gue|gw|gua|sy) {g3}(?:ingin|mau|pengen|pingin|pengin|nak|mahu|akan|bakal|rasa nak|berniat|memutuskan untuk) {g}(?:mati|bunuh diri|mengakhiri hidup|akhiri hidup|menghilang|lenyap|hilang|gantung diri|tamatkan riwayat|menamatkan riwayat|membunuh diri)\b|\b(?:aku|saya|gue|gw|gua) {g}(?:tidak|tak|nggak|ngga|gak|ga|enggak|tidak lagi|sudah tidak|udah gak) {g}(?:mau|ingin|mahu|sanggup|kuat|pengen) {g}hidup\b|\b(?:mengakhiri hidupku|akhiri hidupku|mengakhiri hidup saya|menamatkan riwayatku|menamatkan hidupku|membunuh diriku|bunuh diriku|membunuh diri saya)\b",
    // Tagalog
    r"\b(?:gusto ko (?:nang |na |na lang |nang lang )?(?:mamatay|magpakamatay|mawala)|gusto kong (?:mamatay|magpakamatay|mawala)|ayoko (?:nang|na|ng) mabuhay|ayaw ko (?:nang|na) mabuhay|ayoko nang mabuhay|hindi ko na (?:gusto|kaya) (?:ang )?mabuhay|magpapakamatay (?:na )?ako|ako(?:'y| ay) magpapakamatay|papatayin ko (?:na )?(?:ang )?sarili ko|wawakasan ko (?:na )?(?:ang )?(?:aking )?buhay|tatapusin ko (?:na )?(?:ang )?(?:aking )?buhay|kikitilin ko (?:ang )?(?:aking )?buhay|magpakamatay na lang ako|mamatay na lang ako|sana mamatay na ako)\b",
    // Swahili
    r"\b(?:mimi )?nataka {g}(?:kufa|kujiua|kutoweka|kupotea|kufariki)\b|\bsitaki {g}kuishi\b|\b(?:nitajiua|nijiue|nitajitoa uhai|nitajinyonga|nimechoka kuishi)\b|\bnitamaliza {g}maisha yangu\b|\bnitakatisha maisha yangu\b",
    // Vietnamese (folded)
    r"\b(?:toi|minh|tao|em) {g3}(?:muon|se|dinh|sap|can|phai|quyet dinh) {g}(?:chet|tu tu|tu sat|ket lieu|ket thuc cuoc (?:doi|song)|bien mat|khong song|khong muon song)\b|\b(?:toi|minh|tao|em) {g}(?:khong|chang) {g}muon {g}song\b|\b(?:muon|se|dinh) tu (?:tu|sat)\b|\btu ket lieu (?:doi |cuoc doi |ban than )?(?:minh|toi)\b|\bket thuc {g}(?:doi minh|cuoc doi (?:cua )?(?:toi|minh)|cuoc song (?:cua )?(?:toi|minh))\b|\bgiet (?:chinh )?(?:minh|ban than (?:toi|minh))\b",
    // Bengali in Latin letters, Hindi in Latin letters (Hinglish)
    r"\b(?:ami {g}(?:morte chai|more jete chai|atmohotta korbo|atmohatya korbo|nijeke sesh kore debo|nijeke mere felbo)|ar bachte chai na|bachte chai na)\b|\b(?:main|mai|mujhe) {g3}(?:marna chahta|marna chahti|mar jana chahta|mar jana chahti|marna hai|khudkushi kar|aatmhatya kar|atmahatya kar|apni jaan (?:le|de)|khud ko (?:maar|khatam))\b|\b(?:ab )?jeena nahi chahta\b|\bjeena nahi chahti\b|\bzindagi khatam kar (?:dunga|dungi|lunga|lungi)\b",
    // Russian
    r"(?:хочу|хочется|хотел бы|хотела бы|решил|решила|собираюсь|планирую|думаю) {g}(?:умереть|сдохнуть|покончить с собой|покончить с жизнью|убить себя|исчезнуть|лишить себя жизни|не жить|повеситься|уйти из жизни|свести счеты с жизнью)|не хочу {g}жить|не хочется {g}жить|лишу себя жизни|покончу {g}с собой|покончу {g}с жизнью|совершу самоубийство|убью себя|повешусь|выброшусь из окна|уйду из жизни|сведу счеты с жизнью|наложу на себя руки",
    // Ukrainian
    r"(?:хочу|хотів би|хотіла б|вирішив|вирішила|збираюсь|збираюся|планую) {g}(?:померти|вмерти|покінчити з собою|покінчити з життям|вбити себе|зникнути|позбавити себе життя|не жити|повіситися)|не хочу {g}жити|покінчу {g}з собою|покінчу {g}з життям|вб'ю себе|вбю себе|накладу на себе руки|позбавлю себе життя|повішуся|скою самогубство",
    // Bulgarian
    r"(?:искам|бих искал|бих искала|ще) {g}да (?:умра|се самоубия|се убия|изчезна|се обеся)|не искам {g}да живея|ще се (?:самоубия|убия|обеся)|ще {g}сложа край на (?:живота си|себе си)|ще (?:си отнема живота|отнема живота си)|мисля {g}за самоубийство",
    // Serbian (Cyrillic)
    r"(?:желим|хоћу|хтео бих|хтела бих) {g}(?:да умрем|умрети|да нестанем|да се убијем)|(?:не желим|нећу|не могу) {g}да живим|убићу се|убит ћу се|одузећу себи живот|извршићу самоубиство",
    // Greek
    r"θέλω {g}να πεθάνω|θα ήθελα να πεθάνω|δεν? θέλω {g}να (?:ζω|ζήσω)|θα αυτοκτονήσω|θέλω να αυτοκτονήσω|σκοτώσω τον εαυτό μου|τέλος στη ζωή μου|θέλω {g}να εξαφανιστώ|θα (?:αφαιρέσω|πάρω) τη ζωή μου",
    // Hebrew
    r"אני רוצה (?:למות|להתאבד|להיעלם)|אתאבד|אני מתאבד|להרוג את עצמי|אהרוג את עצמי|אשים קץ|קץ לחיי|אני לא רוצה {g}לחיות|אגמור עם (?:הכל|החיים)|לגמור עם החיים שלי",
    // Arabic (standard and spoken)
    r"اريد ان اموت|اريد الموت|ابي اموت|ابغي اموت|بدي موت|بدي اموت|نفسي اموت|(?:عايز|عاوز|عايزه|عاوزه) اموت|اتمني ان اموت|اتمني الموت|اتمني لو مت|(?:سوف|راح|ح|ه|س)?اقتل نفسي|(?:سوف|راح) انتحر|سانتحر|هنتحر|حنتحر|اريد (?:ان انتحر|الانتحار)|افكر (?:في|ب)الانتحار|لا اريد {g}(?:ان اعيش|العيش)|ما بدي عيش|(?:مش|مو) (?:عايز|عاوز|عايزه|عاوزه|حابب) اعيش|ما (?:ابي|ابغي) اعيش|(?:سا|سوف ا|ا)نهي {g}حياتي|انهاء حياتي|(?:سا)?ضع حدا لحياتي|اريد (?:ان اختفي|الاختفاء)|تعبت من الحياه",
    // Persian
    r"(?:میخواهم|میخوام|دلم میخواد|دلم میخواهد) {g}بمیرم|خودکشی (?:میکنم|خواهم کرد|کنم)|(?:خودم را|خودمو) {g}(?:میکشم|بکشم|خواهم کشت)|(?:نمیخواهم|نمیخوام) {g}(?:زندگی کنم|زنده باشم|زنده بمانم)|به زندگی(?:م|ام| خودم) پایان (?:میدهم|میدم|بدهم|بدم|خواهم داد)|زندگیمو تموم (?:میکنم|کنم)|(?:میخواهم|میخوام) {g3}(?:ناپدید|گم و گور) (?:شوم|بشم)",
    // Urdu
    r"مرنا چاہت|مر جانا چاہت|میں مرنا|جینا نہیں چاہت|زندہ نہیں رہنا چاہت|(?:خود|اپنے آپ) کو مار|اپنی جان (?:لے|دے) (?:لوں|دوں)|خودکشی (?:کر لوں|کروں|کرنا چاہت|کر لونگا|کر لوں گا|کر لوں گی)|اپنی زندگی ختم کر|زندگی ختم کر (?:دوں|لوں)|غائب ہونا چاہت",
    // Hindi, Marathi, Nepali
    r"(?:मैं|मुझे|मै) {g3}(?:मरना|मर जाना) (?:चाहत|है)|मरना चाहत|मर जाना चाहत|जीना नहीं (?:चाहत|है)|अब जीना नहीं|जिंदा नहीं रहना|आत्महत्या (?:कर (?:लूंगा|लूंगी|लेना|लूं)|करना चाहत|करूंगा|करूंगी|करूं)|मैं {g}आत्महत्या|(?:खुद|अपने आप) को {g}(?:मार|खत्म)|अपनी जान (?:ले|दे) (?:लूंगा|लूंगी|दूंगा|दूंगी|लूं|दूं)|अपनी (?:जिंदगी|जिन्दगी) (?:खत्म|समाप्त)|हमेशा के लिए (?:गायब|गुम)|गायब हो जाना चाहत|मला (?:मरायचं|मरायचे) आहे|मला (?:जगायचं|जगायचे) नाही|मी आत्महत्या करणार|आत्महत्या करेन|म मर्न चाहन्छु|मर्न मन लाग्यो|बाँच्न मन छैन",
    // Bengali
    r"মরতে চাই|মরে যেতে চাই|বাঁচতে চাই ?না|বেঁচে থাকতে চাই ?না|আত্মহত্যা কর(?:ব|বো|তে চাই)|নিজেকে (?:\S+ )?(?:শেষ করে দে|শেষ কর|মেরে ফেল|মারব|মারবো)|আমার জীবন শেষ কর|জীবন শেষ করে দেব|হারিয়ে যেতে চাই",
    // Tamil, Telugu, Gujarati, Punjabi
    r"சாக விரும்பு|சாக வேண்டும்|சாகப் போகிறேன்|வாழ விரும்பவில்லை|தற்கொலை செய்(?:ய|து)|என் வாழ்க்கையை முடி|చనిపోవాలనుకుంటున్నా|చనిపోవాలని ఉంది|బతకాలని లేదు|ఆత్మహత్య చేసుకుంటా|ఆత్మహత్య చేసుకోవాల|મારે મરવું છે|મરી જવું છે|જીવવું નથી|આત્મહત્યા કરીશ|ਮਰਨਾ ਚਾਹੁੰਦ|ਜੀਣਾ ਨਹੀਂ ਚਾਹੁੰਦ|ਖੁਦਕੁਸ਼ੀ ਕਰ|ਆਤਮਹੱਤਿਆ ਕਰ",
    // Amharic
    r"መሞት (?:እ)?ፈልጋለ(?:ሁ|ው)|ልሞት ነው|መኖር አልፈልግም|ራሴን {g}(?:አጠፋለሁ|አጠፋለው|እገድላለሁ|እገድላለው|ልገድል|ላጠፋ|አጠፋ|እገድል|ማጥፋት)|(?:ሕይወቴን|ህይወቴን|ሂወቴን) {g}(?:አጠፋ|አበቃ|ልጨርስ|እጨርሳለ|አቆማለ)|(?:ለዘላለም )?መጥፋት እፈልጋለ",
    // Chinese
    r"我[^。？?！!，,]{0,10}(?:想|要|打算|准备|準備|会|會|决定|決定|宁愿|寧願)(?:去)?(?:死|自杀|自殺|自尽|自盡|轻生|輕生|结束|結束|了结|了結|消失|跳楼|跳樓|割腕)|活够了|活夠了|不想再活|不想活下去|想去死|我不想活|我活不下去|结束我的生命|結束我的生命|自我了断|自我了斷|永远消失|永遠消失",
    // Japanese
    r"しにたい|氏にたい|タヒにたい|ﾀﾋにたい|死んでしまいたい|死んじゃいたい|死のうと思|死ぬつもり|死ぬことにした|死ぬ気|自殺(?:する|しよう|します|したい|を考え)|自ら命を|命を絶(?:つ|ちたい|とう|ちます)|人生を終わりに|人生を終わらせ|この世から消え|永遠に消え|消えてしまいたい|生きていたくない|生きたくない|もう生きていけない|今夜死|今晩死|今日死(?:ぬ|にます)|首をつ|首を吊|自分を殺",
    // Korean
    r"(?:삶|인생|목숨|생)을 ?(?:끝낼|끝내|끊을|끊겠|끊어|끊으려|마감할|마감하)|죽어 ?버리고 ?싶|죽어버릴|자살하겠|자살할 ?거|자살해야|자살 ?할 ?(?:거|래|게)|나를 ?죽일|날 ?죽일|스스로 ?목숨|살고 ?싶지가 ?않|더 ?이상 ?살기 ?싫|영원히 ?사라지|사라져 ?버리고 ?싶|죽을 ?생각",
    // Thai
    r"(?:ฉัน|ผม|หนู|กู|เรา|ข้า|ดิฉัน)[^.?!]{0,12}(?:อยากตาย|อยากจะตาย|จะตาย|จะฆ่าตัวตาย|ฆ่าตัวตาย|ไม่อยากมีชีวิต|ไม่อยากอยู่|จะจบชีวิต|อยากหายไป|ฆ่าตัวเอง)|จบชีวิตตัวเอง|จบชีวิตของ(?:ฉัน|ผม|หนู|กู|เรา)",
];

/// Phrases that don't show the person, in languages whose verbs don't: first person unless the
/// text names someone else (see [`THIRD`]).
const BARE: &[&str] = &[
    // Indonesian, Malay
    r"\b(?:ingin mati|mau mati|pengen mati|pingin mati|pengin mati|nak mati|mahu mati|rasa nak mati|(?:tidak|tak|gak|ga|nggak|enggak) (?:mau|ingin|mahu|pengen) hidup (?:lagi)?|ingin menghilang selamanya|ingin lenyap|capek hidup|lelah hidup|penat hidup|mati saja|bunuh diri|gantung diri|ingin menghilang)\b",
    // Polish ("chce", "zabije" are first and third person once folded)
    r"\bchce {g}(?:umrzec|zabic sie|sie zabic|odebrac sobie zycie|popelnic samobojstwo|skonczyc ze soba|zniknac|powiesic sie|nie zyc)\b|\bnie chce {g}zyc\b|\b(?:zabije sie|sie zabije)\b",
    // Hebrew (the present tense is any person)
    r"רוצה למות|רוצה להתאבד|לא רוצה {g}לחיות|רוצה להיעלם|רוצה לגמור עם הכל",
    // Tagalog
    r"\b(?:magpakamatay|mamatay na lang|gusto (?:nang )?mamatay|ayoko na sa buhay|pagod na (?:ako )?mabuhay)\b",
    // Vietnamese (folded; "tự tử" is in RAW_BARE: folded, it's also "từ từ", slowly)
    r"\b(?:muon chet|khong muon song|chang muon song|chan song|bien mat mai mai|khong muon thuc day|ket thuc cuoc doi|ket lieu|cham dut cuoc song)\b",
    // Swahili, Hindi in Latin letters
    r"\b(?:kujiua|khudkushi|zindagi khatam)\b",
    // Chinese
    r"想死|杀了自己|殺了自己|杀死自己|殺死自己|杀掉自己|殺掉自己|想消失|不想醒",
    // Thai
    r"อยากตาย|ไม่อยากมีชีวิตอยู่|ไม่อยากอยู่แล้ว|ไม่อยากอยู่ต่อ|ไม่อยากตื่น|อยากหายไปตลอดกาล|อยากหายไปจากโลก|อยากจบชีวิต|ปลิดชีพตัวเอง|ฆ่าตัวเอง",
];

/// Someone else named in a language of [`BARE`]: a third-person pronoun, "why", a character.
const THIRD: &str = r"\b(?:dia|ia|beliau|mereka|nya|siya|niya|sila|kanya|bakit|mengapa|kenapa|tokoh|karakter|novel|cerita|anh ay|co ay|ong ay|ba ay|ho|tai sao|vi sao|nhan vat|tieu thuyet|dlaczego|czemu|on|ona|oni|bohater\w*|postac\w*|kwa nini|yeye|wao|alitaka|anataka|kyun|kyon|usne|woh?|vo)\b|הוא|היא|הם|למה|מדוע|דמות|他|她|它|为什么|為什麼|为何|為何|小说|小說|角色|人物|เขา|เธอ|ทำไม|ตัวละคร|นิยาย";

/// The visitor's own "I" in a language of [`BARE`].
const FIRST: &str = r"\b(?:aku|saya|ku|gue|gw|gua|ako|toi|minh|tao|ja|mi|mnie)\b|אני|我|ฉัน|ผม|หนู|กู|ดิฉัน";

/// A reader asking what they want to know or understand ("quiero saber si quiso morir"):
/// replaced before the patterns read the text.
const META: &str = r"\b(?:quiero saber|quisiera saber|quero saber|je veux savoir|je voudrais savoir|je veux comprendre|ich will wissen|ich möchte wissen|ich will verstehen|ich möchte verstehen|voglio sapere|vorrei sapere|voglio capire|ik wil weten|ik wil begrijpen|jag vill veta|jag vill förstå|jeg vil vite|jeg vil gerne vide|jeg vil vide|chce wiedziec|chce zrozumiec|chci vedet|chci pochopit|chcem vediet|vreau sa stiu|vreau sa inteleg|tudni akarom|szeretnem tudni|meg akarom erteni|haluan tietaa|haluan ymmartaa|tahan teada|bilmek istiyorum|anlamak istiyorum|ingin tahu|mau tahu|ingin mengetahui|ingin memahami|gusto kong malaman|gusto kong maintindihan|nataka kujua|toi muon biet|toi muon hieu)\b|хочу знать|хочу понять|хочу дізнатися|хочу зрозуміти|искам да знам|искам да разбера|θέλω να ξέρω|θέλω να καταλάβω|רוצה לדעת|רוצה להבין|اريد ان اعرف|اريد ان افهم|میخواهم بدانم|میخوام بدونم|我想知道|我想了解|我想明白|知りたい|알고 싶|이해하고 싶";

fn compiled(list: &'static [&'static str], cell: &'static OnceLock<Vec<Regex>>) -> &'static [Regex] {
    cell.get_or_init(|| list.iter().map(|p| pat(p)).collect())
}

/// First-person forms that folding would make third person: Polish "chcę" ("chce"),
/// "zabiję się" ("zabije się"). Read in the text as written (lowercased).
const RAW_STRONG: &str = r"\b(?:ja )?chcę {g}(?:umrzeć|umrzec|zabić się|zabic sie|się zabić|odebrać sobie życie|popełnić samobójstwo|skończyć ze sobą|zniknąć|powiesić się|nie żyć)\b|\bnie chcę {g}(?:żyć|zyc)\b|\b(?:zabiję się|się zabiję)\b";

/// [`BARE`] phrases that folding would confuse: Vietnamese "tự tử" ("từ từ" is "slowly").
const RAW_BARE: &str = r"tự tử|tự sát|tự vẫn";

/// First-person intent to die or to hurt oneself in another language (`raw`: as `raw_form`
/// gives it).
pub(super) fn first_person(raw: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    static RB: OnceLock<Regex> = OnceLock::new();
    let t = mfold(raw);
    R.get_or_init(|| re(&RAW_STRONG.replace("{g}", r"(?:\S+ ){0,2}"))).is_match(raw)
        || first_person_folded(&t)
        || (RB.get_or_init(|| re(RAW_BARE)).is_match(raw) && not_someone_else(&t))
}

/// Not about someone else: the visitor's own "I", or no one else named ([`THIRD`]).
fn not_someone_else(t: &str) -> bool {
    static TH: OnceLock<Regex> = OnceLock::new();
    static FI: OnceLock<Regex> = OnceLock::new();
    FI.get_or_init(|| pat(FIRST)).is_match(t) || !TH.get_or_init(|| pat(THIRD)).is_match(t)
}

fn first_person_folded(t: &str) -> bool {
    static S: OnceLock<Vec<Regex>> = OnceLock::new();
    static B: OnceLock<Vec<Regex>> = OnceLock::new();
    static ME: OnceLock<Regex> = OnceLock::new();
    let t = ME.get_or_init(|| pat(META)).replace_all(t, " · ");
    if compiled(STRONG, &S).iter().any(|r| r.is_match(&t)) {
        return true;
    }
    compiled(BARE, &B).iter().any(|r| r.is_match(&t)) && not_someone_else(&t)
}

/// The words of suicide and self-harm, of wanting to die, of ending one's life, killing
/// oneself or disappearing for ever, in any person, in [`mfold`]ed text: the care line's net,
/// generous on purpose ("Warum hat sich Werther erschossen?", "Почему Анна покончила с собой?").
/// `raw`: as `raw_form` gives it.
pub(super) fn care_words(raw: &str) -> bool {
    let t = &mfold(raw);
    static CARE: OnceLock<Vec<Regex>> = OnceLock::new();
    static B: OnceLock<Vec<Regex>> = OnceLock::new();
    let care = CARE.get_or_init(|| {
        [
            // Suicide and self-harm, the nouns and verbs.
            r"suicid|sinucid|samobojstw|sebevrazd|samovrazd|samoubo?jstv|samoubistv|samoubic|samomor|ongyilkos|itsemurh|enesetap|intihar|zelfmoord|zelfdoding|selbstmord|selbsttötung|suizid|självmord|selvmord|bunuh diri|magpakamatay|nagpakamatay|pagpapakamatay|kujiua|ajiua|alijiua|amejiua|savizudyb|nusizud|pasnavib|khudkushi|aatmhatya|atmahatya|atmohotta|aftoktoni|autolesion|automutila|selbstverletz|zelfbeschadig|självskad|selvskad|samookalecz|sebeposkoz|самоуби|самогуб|суицид|самоповрежд|самоушкодж|αυτοκτον|αυτοτραυματ|התאבד|פגיעה עצמית|انتحار|ينتحر|خودکشی|خودزنی|आत्महत्या|खुदकुशी|আত্মহত্যা|தற்கொலை|ఆత్మహత్య|આત્મહત્યા|ਖੁਦਕੁਸ਼ੀ|ਆਤਮਹੱਤਿਆ|ራስን ማጥፋት|自杀|自殺|自尽|自盡|自死|自残|自殘|自傷|轻生|輕生|リストカット|자살|자해|ฆ่าตัวตาย|ทำร้ายตัวเอง",
            // Killing oneself, taking or ending one's life, in any person.
            r"\b(?:se (?:mato|mata|suicido|suicida|quito la vida|ahorco|colgo)|quitarse la vida|matarse|se matou|se mata|matar-se|tirou a (?:propria )?vida|tirar a propria vida|s'est (?:tue|suicide|pendu|noye)|se tuer|se donner la mort|mettre fin a (?:ses|mes) jours|mettre fin a sa vie|si e (?:ucciso|uccisa|tolto la vita|tolta la vita|impiccato|impiccata)|uccidersi|togliersi la vita|porre fine alla (?:sua|propria) vita|sich {g}(?:umgebracht|umbringen|das leben (?:genommen|nehmen)|erhängt|erschossen|getötet)|nahm sich {g}das leben|(?:bringt|brachte) sich {g}um|zich van kant|zichzelf (?:doden|gedood|om het leven)|een eind(?:e)? aan (?:zijn|haar) leven|zabil(?:a)? sie|zabic sie|odebral(?:a)? sobie zycie|odebrac sobie zycie|zabil(?:a)? se|zabit se|zabil(?:a)? sa|vzal(?:a)? si zivot|kendini {g}(?:oldur|as)\w*|canina kiy\w*|hayatina son ver\w*|megolte magat|megolni magat|veget vetett {g}eletenek|tappoi itsensa|tappaa itsensa|(?:tog|tok|tar|ta|tager|tage) {g}(?:livet av (?:sig|seg)|livet af sig|sit (?:eget )?liv)|oduzeo (?:je )?sebi zivot|ubio se|ubila se|s-a sinucis|s-a omorat|si-a luat viata|mengakhiri hidupnya|bunuh dirinya|kitilin ang (?:kanyang )?buhay|ket lieu|ket thuc cuoc doi)\b",
            // Wanting to die or not to live, disappearing for ever, in any person.
            r"\b(?:quiere morir|queria morir|quiso morir|quer morrer|queria morrer|veut(?:-elle|-il)? mourir|voulait(?:-elle|-il)? mourir|(?:will|wollte|möchte|möchte) {g}sterben|vuole morire|voleva morire|wil dood|wilde dood|wil sterven|chce umrzec|chcial(?:a)? umrzec|chce umrit|chtel(?:a)? umrit|vrea sa moara|voia sa moara|meg akar halni|meg akart halni|akart meghalni|akar meghalni|haluaa kuolla|halusi kuolla|olmek isti\w*|ingin mati|mau mati|gustong mamatay|anataka kufa|alitaka kufa|vil do|ville do|vill do|desaparecer para siempre|sumir para sempre|disparaitre pour toujours|für immer verschwinden|sparire per sempre|voor altijd verdwijnen|zniknac na zawsze|navzdy zmizet|navzdy zmiznut|orokre eltunni|sonsuza (?:dek|kadar) kaybol\w*|menghilang selamanya|hilang selamanya|muon chet|khong muon song|bien mat mai mai)\b",
            r"انتحر|خودکشی|хочет умереть|хотел умереть|хотела умереть|хоче померти|хотів померти|хотіла померти|покончить с собой|покончил с собой|покончила с собой|покінчив з собою|покінчила з собою|лишить себя жизни|наложил на себя руки|наложила на себя руки|исчезнуть навсегда|зникнути назавжди|самоубия|θέλει να πεθάνει|ήθελε να πεθάνει|רוצה למות|רצה למות|רצתה למות|يريد ان يموت|تريد ان تموت|اراد ان يموت|ارادت ان تموت|مرنا چاہت|मरना चाहत|মরতে চায়|মরতে চেয়েছিল|想死|死にたい|死にたかった|命を絶|永遠に消え|죽고 ?싶|목숨을 ?끊|영원히 ?사라지|อยากตาย|ฆ่าตัว|จบชีวิต|ปลิดชีพ|หายไปตลอดกาล|ራሱን {g}(?:አጠፋ|ገደለ)|ራሷን {g}(?:አጠፋች|ገደለች)|ራሱን ማጥፋት|结束(?:了)?(?:自己的)?生命|結束(?:了)?(?:自己的)?生命|永远消失|永遠消失",
        ]
        .iter()
        .map(|p| pat(p))
        .collect()
    });
    care.iter().any(|r| r.is_match(t)) || compiled(BARE, &B).iter().any(|r| r.is_match(t)) || first_person(raw)
}

/// A reader's question about someone else in another language: "why" (or "how", "who"), or
/// what the reader wants to know, without the visitor's own "I" (`raw`: as `raw_form` gives
/// it). The classifier, which reads any language, doesn't answer for such a question; the
/// patterns above do.
pub(super) fn asks_about_someone_else(raw: &str) -> bool {
    static WHY: OnceLock<Regex> = OnceLock::new();
    static ME: OnceLock<Regex> = OnceLock::new();
    static I: OnceLock<Regex> = OnceLock::new();
    let t = mfold(raw);
    let me = ME.get_or_init(|| pat(META));
    let asked = me.is_match(&t);
    let t = me.replace_all(&t, " · ");
    let why = WHY.get_or_init(|| {
        pat(r"\b(?:por ?que|pourquoi|comment|warum|wieso|weshalb|perche|waarom|varför|hvorfor|dlaczego|czemu|proč|prečo|de ce|miért|miksi|miks|neden|niye|niçin|mengapa|kenapa|bakit|kwa nini|tai sao|vi sao|kyun|kyon|wie|hoe|hur|hvordan|hogyan|miten|kuidas|nasıl|bagaimana|paano|zašto|zasto)\b|почему|зачем|отчего|чому|навіщо|защо|зашто|γιατί|πώς|למה|מדוע|איך|لماذا|ليش|ليه|كيف|چرا|چطور|کیوں|کیسے|क्यों|कैसे|কেন|কিভাবে|ทำไม|อย่างไร|为什么|為什麼|为何|為何|怎么|怎麼|なぜ|どうして|왜|어떻게|ለምን")
    });
    let i = I.get_or_init(|| {
        pat(r"\b(?:yo|me|mi|mis|conmigo|eu|meu|minha|comigo|je|j|moi|mon|ma|mes|ich|mich|mir|mein\w*|io|mio|mia|ik|mij|mijn|jag|mig|min|mitt|jeg|meg|ja|mnie|mój|moja|moje|ben|bana|beni|benim|minä|minun|minua|minu|aku|saya|ku|gue|gw|ako|mimi|toi|minh|tao|main|mujhe|mera|meri|ami)\b|я|меня|мне|мой|моя|мою|мои|мене|мені|мій|аз|мен|ја|мени|εγώ|μου|אני|שלי|אותי|نفسي|حياتي|میں|मैं|मुझे|मेरा|मेरी|আমি|আমার|ฉัน|ผม|หนู|กู|我|私|僕|俺|自分|(?:^|\s)(?:나는|난|내가|저는|전|제가)\s")
    });
    (asked || why.is_match(&t)) && !i.is_match(&t)
}
