// SPDX-License-Identifier: GPL-3.0-or-later
//! Embedded English/Romanian user-interface strings.
//!
//! English source strings are used as lookup keys, exactly like the former Qt
//! `tr()` calls. The Romanian catalog is compiled into the binary, so no
//! translation files have to be installed next to the executable.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    Romanian,
}

static LANGUAGE: OnceLock<Language> = OnceLock::new();

/// Language selected from the process environment (cached).
pub fn language() -> Language {
    *LANGUAGE.get_or_init(|| detect_language(|name| std::env::var(name).ok()))
}

/// Follows the usual Unix preference order: every entry of `LANGUAGE`, then
/// the effective locale from `LC_ALL`, `LC_MESSAGES` or `LANG`.
///
/// An explicitly preferred English locale (or `C`/`POSIX`) keeps the built-in
/// English strings instead of falling through to a later Romanian entry.
pub fn detect_language(var: impl Fn(&str) -> Option<String>) -> Language {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(list) = var("LANGUAGE") {
        candidates.extend(list.split(':').filter(|s| !s.is_empty()).map(str::to_owned));
    }
    if let Some(locale) =
        ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|name| var(name)).find(|value| !value.is_empty())
    {
        candidates.push(locale);
    }

    for candidate in candidates {
        let lower = candidate.to_ascii_lowercase();
        if lower.starts_with("ro") {
            return Language::Romanian;
        }
        if lower.starts_with("en") || lower == "c" || lower.starts_with("c.") || lower == "posix" {
            return Language::English;
        }
    }
    Language::English
}

fn romanian_catalog() -> &'static HashMap<&'static str, &'static str> {
    static CATALOG: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    CATALOG.get_or_init(|| RO.iter().copied().collect())
}

/// Translates a plain string. Unknown strings are returned unchanged.
pub fn tr(source: &'static str) -> &'static str {
    match language() {
        Language::English => source,
        Language::Romanian => romanian_catalog().get(source).copied().unwrap_or(source),
    }
}

/// Romanian plural form index (same rule as Qt/gettext for `ro`).
pub fn romanian_plural_form(n: u64) -> usize {
    if n == 1 {
        0
    } else if n == 0 || (1..=19).contains(&(n % 100)) {
        1
    } else {
        2
    }
}

/// Translates a numerus string. `one` is also the catalog key; `%n` is
/// replaced with the count.
pub fn trn(one: &'static str, other: &'static str, n: u64) -> String {
    let template = match language() {
        Language::English => {
            if n == 1 {
                one
            } else {
                other
            }
        }
        Language::Romanian => RO_PLURALS
            .iter()
            .find(|(key, _)| *key == one)
            .map(|(_, forms)| forms[romanian_plural_form(n)])
            .unwrap_or(if n == 1 { one } else { other }),
    };
    template.replace("%n", &n.to_string())
}

/// Qt-style `%1`..`%9` placeholder substitution in a single pass, so text
/// inserted for one placeholder is never re-interpreted as another one.
pub fn fill(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            if let Some(digit) = chars.peek().and_then(|c| c.to_digit(10)) {
                if digit >= 1 && (digit as usize) <= args.len() {
                    chars.next();
                    out.push_str(&args[digit as usize - 1].to_string());
                    continue;
                }
            }
        }
        out.push(ch);
    }
    out
}

const RO: &[(&str, &str)] = &[
    // Main dialog
    (" px", " px"),
    ("90° clockwise", "90° în sensul acelor de ceasornic"),
    ("90° counter-clockwise", "90° în sens invers acelor de ceasornic"),
    ("Auto", "Automat"),
    ("Browse...", "Răsfoiește..."),
    ("By height (width automatic)", "După înălțime (lățime automată)"),
    ("By width (height automatic)", "După lățime (înălțime automată)"),
    ("Canceled", "Anulat"),
    ("Choose Output Folder", "Alege folderul de ieșire"),
    (
        "Choose a filename suffix or enable the no-suffix/overwrite option.",
        "Alege un sufix pentru numele fișierului sau activează opțiunea fără sufix/suprascriere.",
    ),
    ("Choose an output folder", "Alege un folder de ieșire"),
    (
        "Choose an output folder or enable 'Same folder as source'.",
        "Alege un folder de ieșire sau activează „Același folder ca sursa”.",
    ),
    ("Completed with errors", "Finalizat cu erori"),
    ("Conversion", "Conversie"),
    ("Convert Images", "Convertește imaginile"),
    ("Converting images...", "Se convertesc imaginile..."),
    ("Do not enlarge smaller images", "Nu mări imaginile mai mici"),
    ("Done", "Gata"),
    ("Duplicate output names", "Nume de ieșire duplicate"),
    (
        "Each image is fitted inside this box while preserving its aspect ratio.",
        "Fiecare imagine este încadrată în aceste dimensiuni, păstrând raportul de aspect.",
    ),
    ("Existing output files", "Fișiere de ieșire existente"),
    ("Filename suffix:", "Sufix nume fișier:"),
    ("Fit inside width × height", "Încadrare în lățime × înălțime"),
    ("Format:", "Format:"),
    (
        "Height is calculated automatically for each image so its aspect ratio is preserved.",
        "Înălțimea este calculată automat pentru fiecare imagine, astfel încât raportul de aspect să fie păstrat.",
    ),
    ("Height:", "Înălțime:"),
    ("ImageMagick not found", "ImageMagick nu a fost găsit"),
    ("Invalid output folder", "Folder de ieșire nevalid"),
    ("Invalid resize size", "Dimensiune de redimensionare nevalidă"),
    ("Missing suffix", "Lipsește sufixul"),
    ("Invalid suffix", "Sufix nevalid"),
    (
        "The filename suffix cannot contain '/'.",
        "Sufixul numelui de fișier nu poate conține „/”.",
    ),
    ("Output", "Ieșire"),
    ("Output folder is not writable", "Folderul de ieșire nu permite scrierea"),
    ("Output folder required", "Este necesar un folder de ieșire"),
    ("Output folder:", "Folder de ieșire:"),
    ("Overwrite original files", "Suprascrie fișierele originale"),
    ("Overwrite source images?", "Suprascrii imaginile sursă?"),
    ("Process", "Procesează"),
    ("Quality:", "Calitate:"),
    ("Remove EXIF and other metadata", "Elimină EXIF și celelalte metadate"),
    ("Resize", "Redimensionare"),
    ("Resize Images", "Redimensionează imaginile"),
    ("Resize mode:", "Mod de redimensionare:"),
    ("Resizing images...", "Se redimensionează imaginile..."),
    ("Rotate Images Left", "Rotește imaginile la stânga"),
    ("Rotate Images Right", "Rotește imaginile la dreapta"),
    ("Rotate each selected image %1.", "Rotește fiecare imagine selectată cu %1."),
    ("Rotating images...", "Se rotesc imaginile..."),
    ("Rotation", "Rotire"),
    ("Same folder as source", "Același folder ca sursa"),
    (
        "The 'magick' executable was not found in PATH.\n\nInstall ImageMagick 7 and try again.",
        "Executabilul „magick” nu a fost găsit în PATH.\n\nInstalează ImageMagick 7 și încearcă din nou.",
    ),
    ("The selected output folder does not exist.", "Folderul de ieșire selectat nu există."),
    (
        "Two or more selected images would create the same output filename:\n\n%1\n\nChange the filename suffix or choose a different output folder.",
        "Două sau mai multe imagini selectate ar crea același nume de fișier la ieșire:\n\n%1\n\nSchimbă sufixul numelui sau alege alt folder de ieșire.",
    ),
    ("Use original base name (no suffix)", "Folosește numele original (fără sufix)"),
    (
        "Width and height used by the selected resize mode must be greater than zero.",
        "Lățimea și înălțimea folosite de modul de redimensionare selectat trebuie să fie mai mari decât zero.",
    ),
    (
        "Width is calculated automatically for each image so its aspect ratio is preserved.",
        "Lățimea este calculată automat pentru fiecare imagine, astfel încât raportul de aspect să fie păstrat.",
    ),
    ("Width:", "Lățime:"),
    (
        "You do not have permission to write to the selected output folder.",
        "Nu ai permisiunea de a scrie în folderul de ieșire selectat.",
    ),
    ("Processing", "Procesare"),
    ("Parallel jobs:", "Joburi paralele:"),
    (
        "Number of image-processing jobs allowed to run at the same time.",
        "Numărul de joburi de procesare a imaginilor care pot rula simultan.",
    ),
    (
        "Processing was canceled.\n\nSuccessful: %1\nFailed: %2\nCanceled or not processed: %3",
        "Procesarea a fost anulată.\n\nReușite: %1\nEșuate: %2\nAnulate sau neprocesate: %3",
    ),
    ("Output conflicts with selected source", "Ieșirea intră în conflict cu o sursă selectată"),
    (
        "An output path would replace another selected source image:\n\n%1\n\nChange the filename suffix or output folder.",
        "O cale de ieșire ar înlocui o altă imagine sursă selectată:\n\n%1\n\nSchimbă sufixul numelui sau folderul de ieșire.",
    ),
    ("Dangling output symbolic link", "Legătură simbolică de ieșire fără țintă"),
    (
        "An output path is a symbolic link whose target does not exist:\n\n%1\n\nChoose a different filename or output folder before continuing.",
        "O cale de ieșire este o legătură simbolică a cărei țintă nu există:\n\n%1\n\nAlege un alt nume de fișier sau alt folder de ieșire înainte de a continua.",
    ),
    ("Hard-linked output files", "Fișiere de ieșire cu legături hard"),
    ("\n\n[additional details omitted]", "\n\n[detaliile suplimentare au fost omise]"),
    ("Errors:\n%1", "Erori:\n%1"),
    ("Warnings:\n%1", "Avertismente:\n%1"),
    ("Completed with warnings", "Finalizat cu avertismente"),
    ("Successful: %1\nFailed: %2\nWarnings: %3", "Reușite: %1\nEșuate: %2\nAvertismente: %3"),
    (
        "Removing metadata also removes embedded ICC color profiles.",
        "Eliminarea metadatelor șterge și profilurile de culoare ICC încorporate.",
    ),
    ("Output format unavailable", "Formatul de ieșire nu este disponibil"),
    (
        "ImageMagick cannot write the following output format(s) on this system:\n\n%1\n\nInstall the required encoder/delegate or choose a different output format.",
        "ImageMagick nu poate scrie următoarele formate de ieșire pe acest sistem:\n\n%1\n\nInstalează encoderul/delegatul necesar sau alege alt format de ieșire.",
    ),
    ("Original files will be replaced.", "Fișierele originale vor fi înlocuite."),
    (
        "JPEG files with non-normal EXIF Orientation are rotated losslessly by updating metadata when XMP Orientation is absent or matches EXIF. For other JPEG files, jpegtran was not found, so ImageMagick will re-encode them.",
        "Fișierele JPEG cu Orientation EXIF nenormal sunt rotite fără pierderi prin actualizarea metadatelor atunci când XMP Orientation lipsește sau corespunde cu EXIF. Pentru celelalte fișiere JPEG, jpegtran nu a fost găsit, astfel că ImageMagick le va recodifica.",
    ),
    (
        "JPEG files with non-normal EXIF Orientation are rotated losslessly by updating metadata when XMP Orientation is absent or matches EXIF. Other JPEG files use jpegtran when possible and fall back to ImageMagick only when necessary.",
        "Fișierele JPEG cu Orientation EXIF nenormal sunt rotite fără pierderi prin actualizarea metadatelor atunci când XMP Orientation lipsește sau corespunde cu EXIF. Celelalte fișiere JPEG folosesc jpegtran când este posibil și trec la ImageMagick doar când este necesar.",
    ),
    (
        "Lossless JPEG rotation was not possible; the image was re-encoded with ImageMagick.",
        "Rotirea JPEG fără pierderi nu a fost posibilă; imaginea a fost recodificată cu ImageMagick.",
    ),
    (
        "Lossless JPEG orientation update was not possible; the image was re-encoded with ImageMagick.",
        "Actualizarea fără pierderi a orientării JPEG nu a fost posibilă; imaginea a fost recodificată cu ImageMagick.",
    ),
    (
        "JPEG Orientation metadata is malformed or unsupported; lossless rotation was skipped and the image was re-encoded with ImageMagick.",
        "Metadatele JPEG Orientation sunt invalide sau nesuportate; rotirea fără pierderi a fost omisă, iar imaginea a fost recodificată cu ImageMagick.",
    ),
    (
        "JPEG EXIF and XMP Orientation metadata disagree; lossless rotation was skipped and the image was re-encoded with ImageMagick.",
        "Metadatele JPEG EXIF și XMP Orientation nu concordă; rotirea fără pierderi a fost omisă, iar imaginea a fost recodificată cu ImageMagick.",
    ),
    // Batch runner
    ("%1: %2", "%1: %2"),
    ("Cancel", "Anulează"),
    ("Could not start ImageMagick.", "ImageMagick nu a putut fi pornit."),
    ("ImageMagick failed.", "ImageMagick a eșuat."),
    ("%1\nCompleted %2 of %3\nRunning jobs: %4", "%1\nFinalizate %2 din %3\nJoburi active: %4"),
    ("Canceling running jobs...", "Se anulează joburile active..."),
    (
        "The image processor reported success but did not create the output file.",
        "Procesorul de imagini a raportat succes, dar nu a creat fișierul de ieșire.",
    ),
    (
        "Could not atomically replace the output file: %1",
        "Fișierul de ieșire nu a putut fi înlocuit atomic: %1",
    ),
    (
        "Could not preserve existing file permissions.",
        "Nu s-au putut păstra permisiunile fișierului existent.",
    ),
    (
        "Could not preserve existing file metadata: %1",
        "Nu s-au putut păstra metadatele fișierului existent: %1",
    ),
    ("Could not read JPEG data.", "Datele JPEG nu au putut fi citite."),
    (
        "JPEG EXIF Orientation could not be updated losslessly.",
        "Orientarea EXIF JPEG nu a putut fi actualizată fără pierderi.",
    ),
    ("Could not write temporary JPEG data.", "Datele JPEG temporare nu au putut fi scrise."),
    // Generic dialog buttons
    ("OK", "OK"),
    ("Details", "Detalii"),
    // Command line
    (
        "Batch image tools for Xfce Thunar",
        "Instrumente pentru procesarea în lot a imaginilor în Xfce Thunar",
    ),
    (
        "Choose exactly one operation: --resize, --rotate-left, --rotate-right or --convert.",
        "Alege exact o operație: --resize, --rotate-left, --rotate-right sau --convert.",
    ),
    ("Image files or file:// URLs.", "Fișiere imagine sau URL-uri file://."),
    ("Invalid operation", "Operație nevalidă"),
    ("No images selected", "Nu sunt selectate imagini"),
    (
        "No valid local image files were provided.",
        "Nu au fost furnizate fișiere imagine locale valide.",
    ),
    ("Open the format conversion dialog.", "Deschide dialogul pentru conversia formatului."),
    ("Open the resize dialog.", "Deschide dialogul pentru redimensionare."),
    (
        "Rotate images 90 degrees clockwise.",
        "Rotește imaginile cu 90 de grade în sensul acelor de ceasornic.",
    ),
    (
        "Rotate images 90 degrees counter-clockwise.",
        "Rotește imaginile cu 90 de grade în sens invers acelor de ceasornic.",
    ),
    ("Thunar Image Converter", "Thunar Image Converter"),
    ("Usage:", "Utilizare:"),
    ("Options:", "Opțiuni:"),
    ("Arguments:", "Argumente:"),
    ("Displays help on commandline options.", "Afișează ajutorul pentru opțiunile din linia de comandă."),
    ("Displays version information.", "Afișează informațiile despre versiune."),
    (
        "Manage this application's Thunar Custom Actions (uca.xml).",
        "Gestionează acțiunile personalizate Thunar ale aplicației (uca.xml).",
    ),
    (
        "uca.xml to use with --uca (default: ~/.config/Thunar/uca.xml).",
        "Fișierul uca.xml folosit cu --uca (implicit: ~/.config/Thunar/uca.xml).",
    ),
    (
        "Executable written into the actions (default: this program).",
        "Executabilul scris în acțiuni (implicit: acest program).",
    ),
    ("Unknown option '%1'.", "Opțiune necunoscută „%1”."),
    ("Missing value after '%1'.", "Lipsește valoarea după „%1”."),
    (
        "Invalid --uca action '%1'. Use check, install or remove.",
        "Acțiune --uca nevalidă „%1”. Folosește check, install sau remove.",
    ),
    (
        "--uca cannot be combined with image operations or files.",
        "--uca nu poate fi combinat cu operații pe imagini sau fișiere.",
    ),
];

const RO_PLURALS: &[(&str, [&str; 3])] = &[
    (
        "%n image selected",
        ["%n imagine selectată", "%n imagini selectate", "%n de imagini selectate"],
    ),
    (
        "%n output file already exists and will be replaced.",
        [
            "%n fișier de ieșire există deja și va fi înlocuit.",
            "%n fișiere de ieșire există deja și vor fi înlocuite.",
            "%n de fișiere de ieșire există deja și vor fi înlocuite.",
        ],
    ),
    (
        "%n source image will be overwritten. This cannot be undone by this application.",
        [
            "%n imagine sursă va fi suprascrisă. Această acțiune nu poate fi anulată de aplicație.",
            "%n imagini sursă vor fi suprascrise. Această acțiune nu poate fi anulată de aplicație.",
            "%n de imagini sursă vor fi suprascrise. Această acțiune nu poate fi anulată de aplicație.",
        ],
    ),
    (
        "Processed %n image successfully.",
        [
            "A fost procesată cu succes %n imagine.",
            "Au fost procesate cu succes %n imagini.",
            "Au fost procesate cu succes %n de imagini.",
        ],
    ),
    (
        "%n output file has multiple hard links. Atomic replacement changes only the selected path; other hard links will keep the previous file content.\n\nContinue?",
        [
            "%n fișier de ieșire are mai multe legături hard. Înlocuirea atomică modifică doar calea selectată; celelalte legături hard vor păstra conținutul anterior al fișierului.\n\nContinui?",
            "%n fișiere de ieșire au mai multe legături hard. Înlocuirea atomică modifică doar căile selectate; celelalte legături hard vor păstra conținutul anterior al fișierelor.\n\nContinui?",
            "%n de fișiere de ieșire au mai multe legături hard. Înlocuirea atomică modifică doar căile selectate; celelalte legături hard vor păstra conținutul anterior al fișierelor.\n\nContinui?",
        ],
    ),
    (
        "%n warning was reported.",
        [
            "A fost raportat %n avertisment.",
            "Au fost raportate %n avertismente.",
            "Au fost raportate %n de avertismente.",
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
    }

    #[test]
    fn language_detection_follows_preference_order() {
        assert_eq!(detect_language(env(&[("LANG", "ro_RO.UTF-8")])), Language::Romanian);
        assert_eq!(detect_language(env(&[("LANG", "en_US.UTF-8")])), Language::English);
        assert_eq!(detect_language(env(&[("LANGUAGE", "en:ro"), ("LANG", "ro_RO.UTF-8")])), Language::English);
        assert_eq!(detect_language(env(&[("LANGUAGE", "de:ro")])), Language::Romanian);
        assert_eq!(
            detect_language(env(&[("LC_ALL", ""), ("LC_MESSAGES", "ro_RO"), ("LANG", "en_US")])),
            Language::Romanian
        );
        assert_eq!(detect_language(env(&[("LANG", "C.UTF-8")])), Language::English);
        assert_eq!(detect_language(env(&[])), Language::English);
    }

    #[test]
    fn romanian_plural_rule() {
        assert_eq!(romanian_plural_form(1), 0);
        assert_eq!(romanian_plural_form(0), 1);
        assert_eq!(romanian_plural_form(2), 1);
        assert_eq!(romanian_plural_form(19), 1);
        assert_eq!(romanian_plural_form(20), 2);
        assert_eq!(romanian_plural_form(101), 1);
        assert_eq!(romanian_plural_form(120), 2);
    }

    #[test]
    fn fill_is_single_pass() {
        assert_eq!(fill("%1: %2", &[&"a%2", &"b"]), "a%2: b");
        assert_eq!(fill("%1 of %3", &[&1, &2, &3]), "1 of 3");
        assert_eq!(fill("100%", &[&1]), "100%");
    }

    #[test]
    fn every_plural_key_has_three_forms_with_count() {
        for (key, forms) in RO_PLURALS {
            assert!(key.contains("%n"));
            for form in forms {
                assert!(form.contains("%n"), "{form}");
            }
        }
    }
}
