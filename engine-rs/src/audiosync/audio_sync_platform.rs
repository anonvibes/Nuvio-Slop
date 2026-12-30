//! Port of AudioSyncPlatform.kt + AudioSyncPlatform.desktop.kt + AudioSyncCompat.kt.

use once_cell::sync::Lazy;

/// Store name from AudioSyncPlatform.desktop.kt.
pub const AUDIO_SYNC_SETTINGS_STORE: &str = "audio_sync_settings";

/// Kotlin top-level `ensureAudioSyncInitialized()`: loads the settings from the store and initializes
/// the speech model once. Does nothing before `audiosync::register` has run.
pub fn ensure_audio_sync_initialized() {
    if let Some(app) = super::current_app() {
        app.audiosync.ensure_audio_sync_initialized();
    }
}

/// ISO 639-1 code, ISO 639-2/T code, English name (as Java's Locale gives them).
const LANGUAGES: &str = "aa aar Afar,ab abk Abkhazian,ae ave Avestan,af afr Afrikaans,ak aka Akan,am amh Amharic,\
an arg Aragonese,ar ara Arabic,as asm Assamese,av ava Avaric,ay aym Aymara,az aze Azerbaijani,ba bak Bashkir,\
be bel Belarusian,bg bul Bulgarian,bh bih Bihari,bi bis Bislama,bm bam Bambara,bn ben Bangla,bo bod Tibetan,\
br bre Breton,bs bos Bosnian,ca cat Catalan,ce che Chechen,ch cha Chamorro,co cos Corsican,cr cre Cree,\
cs ces Czech,cu chu Church Slavic,cv chv Chuvash,cy cym Welsh,da dan Danish,de deu German,dv div Divehi,\
dz dzo Dzongkha,ee ewe Ewe,el ell Greek,en eng English,eo epo Esperanto,es spa Spanish,et est Estonian,\
eu eus Basque,fa fas Persian,ff ful Fulah,fi fin Finnish,fj fij Fijian,fo fao Faroese,fr fra French,\
fy fry Western Frisian,ga gle Irish,gd gla Scottish Gaelic,gl glg Galician,gn grn Guarani,gu guj Gujarati,\
gv glv Manx,ha hau Hausa,he heb Hebrew,hi hin Hindi,ho hmo Hiri Motu,hr hrv Croatian,ht hat Haitian Creole,\
hu hun Hungarian,hy hye Armenian,hz her Herero,ia ina Interlingua,id ind Indonesian,ie ile Interlingue,\
ig ibo Igbo,ii iii Sichuan Yi,ik ipk Inupiaq,in ind Indonesian,io ido Ido,is isl Icelandic,it ita Italian,\
iu iku Inuktitut,iw heb Hebrew,ja jpn Japanese,ji yid Yiddish,jv jav Javanese,ka kat Georgian,kg kon Kongo,\
ki kik Kikuyu,kj kua Kuanyama,kk kaz Kazakh,kl kal Kalaallisut,km khm Khmer,kn kan Kannada,ko kor Korean,\
kr kau Kanuri,ks kas Kashmiri,ku kur Kurdish,kv kom Komi,kw cor Cornish,ky kir Kyrgyz,la lat Latin,\
lb ltz Luxembourgish,lg lug Ganda,li lim Limburgish,ln lin Lingala,lo lao Lao,lt lit Lithuanian,\
lu lub Luba-Katanga,lv lav Latvian,mg mlg Malagasy,mh mah Marshallese,mi mri Maori,mk mkd Macedonian,\
ml mal Malayalam,mn mon Mongolian,mr mar Marathi,ms msa Malay,mt mlt Maltese,my mya Burmese,na nau Nauru,\
nb nob Norwegian Bokm\u{e5}l,nd nde North Ndebele,ne nep Nepali,ng ndo Ndonga,nl nld Dutch,\
nn nno Norwegian Nynorsk,no nor Norwegian,nr nbl South Ndebele,nv nav Navajo,ny nya Nyanja,oc oci Occitan,\
oj oji Ojibwa,om orm Oromo,or ori Odia,os oss Ossetic,pa pan Punjabi,pi pli Pali,pl pol Polish,ps pus Pashto,\
pt por Portuguese,qu que Quechua,rm roh Romansh,rn run Rundi,ro ron Romanian,ru rus Russian,\
rw kin Kinyarwanda,sa san Sanskrit,sc srd Sardinian,sd snd Sindhi,se sme Northern Sami,sg sag Sango,\
si sin Sinhala,sk slk Slovak,sl slv Slovenian,sm smo Samoan,sn sna Shona,so som Somali,sq sqi Albanian,\
sr srp Serbian,ss ssw Swati,st sot Southern Sotho,su sun Sundanese,sv swe Swedish,sw swa Swahili,ta tam Tamil,\
te tel Telugu,tg tgk Tajik,th tha Thai,ti tir Tigrinya,tk tuk Turkmen,tl tgl Tagalog,tn tsn Tswana,\
to ton Tongan,tr tur Turkish,ts tso Tsonga,tt tat Tatar,tw twi Twi,ty tah Tahitian,ug uig Uyghur,\
uk ukr Ukrainian,ur urd Urdu,uz uzb Uzbek,ve ven Venda,vi vie Vietnamese,vo vol Volap\u{fc}k,wa wln Walloon,\
wo wol Wolof,xh xho Xhosa,yi yid Yiddish,yo yor Yoruba,za zha Zhuang,zh zho Chinese,zu zul Zulu";

static TABLE: Lazy<Vec<(&'static str, &'static str, String)>> = Lazy::new(|| {
    LANGUAGES
        .split(',')
        .filter_map(|entry| {
            let mut parts = entry.trim().splitn(3, ' ');
            Some((parts.next()?, parts.next()?, parts.next()?.to_lowercase()))
        })
        .collect()
});

/// "english"/"en" -> "eng". `value` is the whole lowercased label, `code` its first word.
pub fn audio_sync_iso3_language(value: &str, code: &str) -> Option<String> {
    if code.len() == 2 {
        if let Some(entry) = TABLE.iter().find(|e| e.0 == code) {
            return Some(entry.1.to_string());
        }
    }
    if code.chars().count() == 3 {
        return Some(code.to_string());
    }
    let name = value.split('(').next().unwrap_or(value).trim();
    TABLE
        .iter()
        .find(|e| e.2 == name)
        .or_else(|| TABLE.iter().find(|e| e.2.chars().count() >= 4 && name.starts_with(&e.2)))
        .map(|e| e.1.to_string())
}

pub fn start_audio_sync_thread(name: &str, body: impl FnOnce() + Send + 'static) {
    if std::thread::Builder::new().name(name.to_string()).spawn(body).is_err() {
        crate::core::log::line("NuvioAudioSync", "could not start an audio sync thread");
    }
}

/// Monotonic nanoseconds since the first call.
pub fn audio_sync_nano_time() -> i64 {
    static ORIGIN: Lazy<std::time::Instant> = Lazy::new(std::time::Instant::now);
    ORIGIN.elapsed().as_nanos() as i64
}

/// Kotlin `roundToLong` (halves round up).
pub fn kround(value: f64) -> i64 {
    (value + 0.5).floor() as i64
}

/// Kotlin `Double.toFixed(digits)`.
pub fn to_fixed(value: f64, digits: i32) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let mut scale = 1i64;
    for _ in 0..digits.max(0) {
        scale *= 10;
    }
    let scaled = kround(value * scale as f64);
    let magnitude = scaled.abs();
    let whole = magnitude / scale;
    let sign = if scaled < 0 { "-" } else { "" };
    if digits <= 0 {
        return format!("{sign}{whole}");
    }
    format!("{sign}{whole}.{:0width$}", magnitude % scale, width = digits as usize)
}

/// Kotlin `LongArray.binarySearchCompat(key)`.
pub fn binary_search_compat(values: &[i64], key: i64) -> i32 {
    let mut low = 0i32;
    let mut high = values.len() as i32 - 1;
    while low <= high {
        let mid = (low + high) / 2;
        let value = values[mid as usize];
        if value < key {
            low = mid + 1;
        } else if value > key {
            high = mid - 1;
        } else {
            return mid;
        }
    }
    -(low + 1)
}
