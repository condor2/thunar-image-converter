// SPDX-License-Identifier: GPL-3.0-or-later
//! Embedded English/Romanian/French user-interface strings.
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
    French,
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
        if lower.starts_with("fr") {
            return Language::French;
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

fn french_catalog() -> &'static HashMap<&'static str, &'static str> {
    static CATALOG: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    CATALOG.get_or_init(|| FR.iter().copied().collect())
}

/// Translates a plain string. Unknown strings are returned unchanged.
pub fn tr(source: &'static str) -> &'static str {
    match language() {
        Language::English => source,
        Language::Romanian => romanian_catalog().get(source).copied().unwrap_or(source),
        Language::French => french_catalog().get(source).copied().unwrap_or(source),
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
/// French plural form index
pub fn french_plural_form(n: u64) -> usize { if n < 2 { 0 } else { 1 } }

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
        Language::French => FR_PLURALS
            .iter()
            .find(|(key, _)| *key == one)
            .map(|(_, forms)| forms[french_plural_form(n)])
            .unwrap_or(if n == 1 { one } else { other }),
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
const FR: &[(&str, &str)] = &[
    // Main dialog
    (" px", " px"),
    ("90° clockwise", "90° dans le sens horaire"),
    ("90° counter-clockwise", "90° dans le sens antihoraire"),
    ("Auto", "Automatique"),
    ("Browse...", "Parcourir..."),
    ("By height (width automatic)", "Par hauteur (largeur automatique)"),
    ("By width (height automatic)", "Par largeur (hauteur automatique)"),
    ("Canceled", "Annulé"),
    ("Choose Output Folder", "Choisir le dossier de sortie"),
    (
        "Choose a filename suffix or enable the no-suffix/overwrite option.",
        "Choisissez un suffixe de nom de fichier ou activez l'option sans suffixe/écrasement.",
    ),
    ("Choose an output folder", "Choisissez un dossier de sortie"),
    (
        "Choose an output folder or enable 'Same folder as source'.",
        "Choisissez un dossier de sortie ou activez «\u{a0}Même dossier que la source\u{a0}».",
    ),
    ("Completed with errors", "Terminé avec des erreurs"),
    ("Conversion", "Conversion"),
    ("Convert Images", "Convertir les images"),
    ("Converting images...", "Conversion des images..."),
    ("Do not enlarge smaller images", "Ne pas agrandir les images plus petites"),
    ("Done", "Terminé"),
    ("Duplicate output names", "Noms de sortie en double"),
    (
        "Each image is fitted inside this box while preserving its aspect ratio.",
        "Chaque image est ajustée à l'intérieur de ces dimensions en conservant son rapport d'aspect.",
    ),
    ("Existing output files", "Fichiers de sortie existants"),
    ("Filename suffix:", "Suffixe du nom de fichier\u{a0}:"),
    ("Fit inside width × height", "Ajuster dans largeur × hauteur"),
    ("Format:", "Format\u{a0}:"),
    (
        "Height is calculated automatically for each image so its aspect ratio is preserved.",
        "La hauteur est calculée automatiquement pour chaque image afin de conserver son rapport d'aspect.",
    ),
    ("Height:", "Hauteur\u{a0}:"),
    ("ImageMagick not found", "ImageMagick introuvable"),
    ("Invalid output folder", "Dossier de sortie invalide"),
    ("Invalid resize size", "Dimensions de redimensionnement invalides"),
    ("Missing suffix", "Suffixe manquant"),
    ("Invalid suffix", "Suffixe invalide"),
    (
        "The filename suffix cannot contain '/'.",
        "Le suffixe du nom de fichier ne peut pas contenir «\u{a0}/\u{a0}».",
    ),
    ("Output", "Sortie"),
    ("Output folder is not writable", "Le dossier de sortie n'est pas accessible en écriture"),
    ("Output folder required", "Dossier de sortie requis"),
    ("Output folder:", "Dossier de sortie\u{a0}:"),
    ("Overwrite original files", "Écraser les fichiers originaux"),
    ("Overwrite source images?", "Écraser les images source\u{a0}?"),
    ("Process", "Traiter"),
    ("Quality:", "Qualité\u{a0}:"),
    ("Remove EXIF and other metadata", "Supprimer les données EXIF et autres métadonnées"),
    ("Resize", "Redimensionnement"),
    ("Resize Images", "Redimensionner les images"),
    ("Resize mode:", "Mode de redimensionnement\u{a0}:"),
    ("Resizing images...", "Redimensionnement des images..."),
    ("Rotate Images Left", "Pivoter les images à gauche"),
    ("Rotate Images Right", "Pivoter les images à droite"),
    ("Rotate each selected image %1.", "Faire pivoter chaque image sélectionnée de %1."),
    ("Rotating images...", "Rotation des images..."),
    ("Rotation", "Rotation"),
    ("Same folder as source", "Même dossier que la source"),
    (
        "The 'magick' executable was not found in PATH.\n\nInstall ImageMagick 7 and try again.",
        "L'exécutable «\u{a0}magick\u{a0}» est introuvable dans le PATH.\n\nInstallez ImageMagick 7 et réessayez.",
    ),
    ("The selected output folder does not exist.", "Le dossier de sortie sélectionné n'existe pas."),
    (
        "Two or more selected images would create the same output filename:\n\n%1\n\nChange the filename suffix or choose a different output folder.",
        "Au moins deux images sélectionnées créeraient le même nom de fichier de sortie\u{a0}:\n\n%1\n\nModifiez le suffixe du nom de fichier ou choisissez un autre dossier de sortie.",
    ),
    ("Use original base name (no suffix)", "Utiliser le nom d'origine (sans suffixe)"),
    (
        "Width and height used by the selected resize mode must be greater than zero.",
        "La largeur et la hauteur utilisées par le mode de redimensionnement sélectionné doivent être supérieures à zéro.",
    ),
    (
        "Width is calculated automatically for each image so its aspect ratio is preserved.",
        "La largeur est calculée automatiquement pour chaque image afin de conserver son rapport d'aspect.",
    ),
    ("Width:", "Largeur\u{a0}:"),
    (
        "You do not have permission to write to the selected output folder.",
        "Vous n'avez pas l'autorisation d'écrire dans le dossier de sortie sélectionné.",
    ),
    ("Processing", "Traitement"),
    ("Parallel jobs:", "Tâches parallèles\u{a0}:"),
    (
        "Number of image-processing jobs allowed to run at the same time.",
        "Nombre de tâches de traitement d'images pouvant s'exécuter en même temps.",
    ),
    (
        "Processing was canceled.\n\nSuccessful: %1\nFailed: %2\nCanceled or not processed: %3",
        "Le traitement a été annulé.\n\nRéussies\u{a0}: %1\nÉchouées\u{a0}: %2\nAnnulées ou non traitées\u{a0}: %3",
    ),
    ("Output conflicts with selected source", "La sortie est en conflit avec une source sélectionnée"),
    (
        "An output path would replace another selected source image:\n\n%1\n\nChange the filename suffix or output folder.",
        "Un chemin de sortie remplacerait une autre image source sélectionnée\u{a0}:\n\n%1\n\nModifiez le suffixe du nom de fichier ou le dossier de sortie.",
    ),
    ("Dangling output symbolic link", "Lien symbolique de sortie orphelin"),
    (
        "An output path is a symbolic link whose target does not exist:\n\n%1\n\nChoose a different filename or output folder before continuing.",
        "Un chemin de sortie est un lien symbolique dont la cible n'existe pas\u{a0}:\n\n%1\n\nChoisissez un autre nom de fichier ou un autre dossier de sortie avant de continuer.",
    ),
    ("Hard-linked output files", "Fichiers de sortie avec liens physiques"),
    ("\n\n[additional details omitted]", "\n\n[détails supplémentaires omis]"),
    ("Errors:\n%1", "Erreurs\u{a0}:\n%1"),
    ("Warnings:\n%1", "Avertissements\u{a0}:\n%1"),
    ("Completed with warnings", "Terminé avec des avertissements"),
    (
        "Successful: %1\nFailed: %2\nWarnings: %3",
        "Réussies\u{a0}: %1\nÉchouées\u{a0}: %2\nAvertissements\u{a0}: %3",
    ),
    (
        "Removing metadata also removes embedded ICC color profiles.",
        "La suppression des métadonnées supprime aussi les profils de couleur ICC intégrés.",
    ),
    ("Output format unavailable", "Format de sortie indisponible"),
    (
        "ImageMagick cannot write the following output format(s) on this system:\n\n%1\n\nInstall the required encoder/delegate or choose a different output format.",
        "ImageMagick ne peut pas écrire les formats de sortie suivants sur ce système\u{a0}:\n\n%1\n\nInstallez l'encodeur ou le délégué nécessaire, ou choisissez un autre format de sortie.",
    ),
    ("Original files will be replaced.", "Les fichiers originaux seront remplacés."),
    (
        "JPEG files with non-normal EXIF Orientation are rotated losslessly by updating metadata when XMP Orientation is absent or matches EXIF. For other JPEG files, jpegtran was not found, so ImageMagick will re-encode them.",
        "Les fichiers JPEG dont l'orientation EXIF n'est pas normale sont pivotés sans perte en mettant à jour les métadonnées lorsque l'orientation XMP est absente ou identique à l'EXIF. Pour les autres fichiers JPEG, jpegtran est introuvable\u{a0}: ImageMagick les réencodera.",
    ),
    (
        "JPEG files with non-normal EXIF Orientation are rotated losslessly by updating metadata when XMP Orientation is absent or matches EXIF. Other JPEG files use jpegtran when possible and fall back to ImageMagick only when necessary.",
        "Les fichiers JPEG dont l'orientation EXIF n'est pas normale sont pivotés sans perte en mettant à jour les métadonnées lorsque l'orientation XMP est absente ou identique à l'EXIF. Les autres fichiers JPEG utilisent jpegtran lorsque c'est possible et ne basculent vers ImageMagick qu'en cas de nécessité.",
    ),
    (
        "Lossless JPEG rotation was not possible; the image was re-encoded with ImageMagick.",
        "La rotation JPEG sans perte n'a pas été possible ; l'image a été réencodée avec ImageMagick.",
    ),
    (
        "Lossless JPEG orientation update was not possible; the image was re-encoded with ImageMagick.",
        "La mise à jour sans perte de l'orientation JPEG n'a pas été possible ; l'image a été réencodée avec ImageMagick.",
    ),
    (
        "JPEG Orientation metadata is malformed or unsupported; lossless rotation was skipped and the image was re-encoded with ImageMagick.",
        "Les métadonnées d'orientation JPEG sont mal formées ou non prises en charge ; la rotation sans perte a été ignorée et l'image a été réencodée avec ImageMagick.",
    ),
    (
        "JPEG EXIF and XMP Orientation metadata disagree; lossless rotation was skipped and the image was re-encoded with ImageMagick.",
        "Les métadonnées d'orientation JPEG EXIF et XMP ne concordent pas ; la rotation sans perte a été ignorée et l'image a été réencodée avec ImageMagick.",
    ),
    // Batch runner
    ("%1: %2", "%1\u{a0}: %2"),
    ("Cancel", "Annuler"),
    ("Could not start ImageMagick.", "Impossible de démarrer ImageMagick."),
    ("ImageMagick failed.", "ImageMagick a échoué."),
    (
        "%1\nCompleted %2 of %3\nRunning jobs: %4",
        "%1\n%2 terminées sur %3\nTâches en cours\u{a0}: %4",
    ),
    ("Canceling running jobs...", "Annulation des tâches en cours..."),
    (
        "The image processor reported success but did not create the output file.",
        "Le processeur d'images a signalé un succès mais n'a pas créé le fichier de sortie.",
    ),
    (
        "Could not atomically replace the output file: %1",
        "Impossible de remplacer le fichier de sortie de façon atomique\u{a0}: %1",
    ),
    (
        "Could not preserve existing file permissions.",
        "Impossible de conserver les permissions du fichier existant.",
    ),
    (
        "Could not preserve existing file metadata: %1",
        "Impossible de conserver les métadonnées du fichier existant\u{a0}: %1",
    ),
    ("Could not read JPEG data.", "Impossible de lire les données JPEG."),
    (
        "JPEG EXIF Orientation could not be updated losslessly.",
        "L'orientation EXIF JPEG n'a pas pu être mise à jour sans perte.",
    ),
    ("Could not write temporary JPEG data.", "Impossible d'écrire les données JPEG temporaires."),
    // Generic dialog buttons
    ("OK", "OK"),
    ("Details", "Détails"),
    // Command line
    (
        "Batch image tools for Xfce Thunar",
        "Outils de traitement d'images par lot pour Xfce Thunar",
    ),
    (
        "Choose exactly one operation: --resize, --rotate-left, --rotate-right or --convert.",
        "Choisissez exactement une opération\u{a0}: --resize, --rotate-left, --rotate-right ou --convert.",
    ),
    ("Image files or file:// URLs.", "Fichiers image ou URL file://."),
    ("Invalid operation", "Opération invalide"),
    ("No images selected", "Aucune image sélectionnée"),
    (
        "No valid local image files were provided.",
        "Aucun fichier image local valide n'a été fourni.",
    ),
    ("Open the format conversion dialog.", "Ouvre la boîte de dialogue de conversion de format."),
    ("Open the resize dialog.", "Ouvre la boîte de dialogue de redimensionnement."),
    (
        "Rotate images 90 degrees clockwise.",
        "Fait pivoter les images de 90 degrés dans le sens horaire.",
    ),
    (
        "Rotate images 90 degrees counter-clockwise.",
        "Fait pivoter les images de 90 degrés dans le sens antihoraire.",
    ),
    ("Thunar Image Converter", "Thunar Image Converter"),
    ("Usage:", "Utilisation\u{a0}:"),
    ("Options:", "Options\u{a0}:"),
    ("Arguments:", "Arguments\u{a0}:"),
    (
        "Displays help on commandline options.",
        "Affiche l'aide sur les options de la ligne de commande.",
    ),
    ("Displays version information.", "Affiche les informations de version."),
    (
        "Manage this application's Thunar Custom Actions (uca.xml).",
        "Gère les actions personnalisées Thunar de l'application (uca.xml).",
    ),
    (
        "uca.xml to use with --uca (default: ~/.config/Thunar/uca.xml).",
        "Fichier uca.xml à utiliser avec --uca (par défaut\u{a0}: ~/.config/Thunar/uca.xml).",
    ),
    (
        "Executable written into the actions (default: this program).",
        "Exécutable écrit dans les actions (par défaut\u{a0}: ce programme).",
    ),
    ("Unknown option '%1'.", "Option inconnue «\u{a0}%1\u{a0}»."),
    ("Missing value after '%1'.", "Valeur manquante après «\u{a0}%1\u{a0}»."),
    (
        "Invalid --uca action '%1'. Use check, install or remove.",
        "Action --uca invalide «\u{a0}%1\u{a0}». Utilisez check, install ou remove.",
    ),
    (
        "--uca cannot be combined with image operations or files.",
        "--uca ne peut pas être combiné avec des opérations sur les images ou des fichiers.",
    ),
];

const FR_PLURALS: &[(&str, [&str; 2])] = &[
    (
        "%n image selected",
        ["%n image sélectionnée", "%n images sélectionnées"],
    ),
    (
        "%n output file already exists and will be replaced.",
        [
            "%n fichier de sortie existe déjà et sera remplacé.",
            "%n fichiers de sortie existent déjà et seront remplacés.",
        ],
    ),
    (
        "%n source image will be overwritten. This cannot be undone by this application.",
        [
            "%n image source sera écrasée. Cette action ne peut pas être annulée par cette application.",
            "%n images source seront écrasées. Cette action ne peut pas être annulée par cette application.",
        ],
    ),
    (
        "Processed %n image successfully.",
        [
            "%n image a été traitée avec succès.",
            "%n images ont été traitées avec succès.",
        ],
    ),
    (
        "%n output file has multiple hard links. Atomic replacement changes only the selected path; other hard links will keep the previous file content.\n\nContinue?",
        [
            "%n fichier de sortie a plusieurs liens physiques. Le remplacement atomique ne modifie que le chemin sélectionné ; les autres liens physiques conserveront l'ancien contenu du fichier.\n\nContinuer\u{a0}?",
            "%n fichiers de sortie ont plusieurs liens physiques. Le remplacement atomique ne modifie que les chemins sélectionnés ; les autres liens physiques conserveront l'ancien contenu des fichiers.\n\nContinuer\u{a0}?",
        ],
    ),
    (
        "%n warning was reported.",
        [
            "%n avertissement a été signalé.",
            "%n avertissements ont été signalés.",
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
