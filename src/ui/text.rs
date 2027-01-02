//! All words the window shows, in English and in Spanish, and how sizes, dates and counts are written.
//! Each has a name in capitals, like the constant that it would be if there were only one language.
#![allow(non_snake_case)]

use super::ffi::{FileTimeToSystemTime, GetLocaleInfoEx, SystemTimeToTzSpecificLocalTime, Time};
use findr_core::lang::{pick, spanish};

macro_rules! words {
    ($($(#[$about:meta])* $name:ident = $english:literal, $spanish:literal;)*) => {
        $($(#[$about])* pub fn $name() -> &'static str { pick($english, $spanish) })*
    };
}

words! {
    SEARCH = "Search", "Buscar";
}

pub fn COLUMNS() -> [&'static str; 4] {
    findr_core::save::columns()
}

words! {
    TYPE_SOMETHING = "Type to search", "Escribe para buscar";
    NOTHING = "Nothing found", "Sin resultados";
    LOOKING = "Looking inside", "Buscando dentro";
    IN_DOCUMENTS = "Inside documents", "En documentos";
    IN_ARCHIVES = "Inside archives", "En comprimidos";
    TEXT_INSIDE = "Text inside", "Texto que contiene";
    READING = "Reading your drives", "Leyendo tus unidades";
    DID_YOU_MEAN = "Did you mean", "¿Quisiste decir";
    COPIES_ALONE =
        "copies: works only without a search inside files",
        "copies: solo funciona sin buscar dentro de los archivos";
}

pub fn enter_takes(word: &str) -> String {
    if spanish() {
        return format!("Pulsa Enter para buscar «{word}»");
    }
    format!("Press Enter to search for \u{201C}{word}\u{201D}")
}

/// Stands in front of the path of a file that is there several times.
pub fn copy_of(k: usize, all: usize) -> String {
    format!("{} {} {} · ", number(k), pick("of", "de"), number(all))
}

/// Of the window, so that the words in the row below the search field don't meet.
pub fn least_width() -> i32 {
    if spanish() { 700 } else { 640 }
}

pub fn NO_SERVICE() -> [&'static str; 2] {
    [
        pick("FindR needs a small service to read your drives.", "FindR necesita un pequeño servicio para leer tus unidades."),
        pick("Windows asks for admin rights, only this once.", "Windows pide permisos de administrador, solo esta vez."),
    ]
}

words! {
    INSTALL = "Install", "Instalar";
    UPDATE_TITLE = "Update FindR?", "¿Actualizar FindR?";
    UPDATE = "Update", "Actualizar";
    NOT_INSTALLED = "The service could not be installed", "No se pudo instalar el servicio";
}

words! {
    OPEN = "Open", "Abrir";
    SHOW = "Show in folder", "Mostrar en la carpeta";
    COPY_PATH = "Copy path", "Copiar ruta";
    COPY = "Copy", "Copiar";
    OPEN_WITH = "Open with", "Abrir con";
    PROPERTIES = "Properties", "Propiedades";
    RENAME = "Rename", "Cambiar nombre";
    DELETE = "Delete", "Eliminar";
    SAVE = "Save", "Guardar";
    CANCEL = "Cancel", "Cancelar";
    UNDO = "Undo", "Deshacer";
    OFFLINE = "Offline · ", "Sin conexión · ";
    OPENED = "Opened · ", "Abierto · ";
    FORGOTTEN = "Forgotten", "Archivos abiertos olvidados";
}

pub fn SORT() -> [&'static str; 4] {
    if spanish() {
        return ["Ordenar por nombre", "Ordenar por ruta", "Ordenar por tamaño", "Ordenar por fecha"];
    }
    ["Sort by name", "Sort by path", "Sort by size", "Sort by date"]
}

words! {
    SAVE_RESULTS = "Save results", "Guardar resultados";
    SETTINGS = "Settings", "Configuración";
    QUIT = "Quit FindR", "Salir de FindR";
}

words! {
    DRAG_IN_ARCHIVE =
        "This is inside an archive, so it can't be dragged out",
        "Está dentro de un archivo comprimido y no se puede arrastrar fuera";
    NOT_DRAGGED =
        "This can't be dragged out. Copy and paste works",
        "No se puede arrastrar fuera. Copiar y pegar sí funciona";
    COPIED = "Path copied", "Ruta copiada";
    COPIED_FILES = "Copied", "Copiado";
    COPIED_ONLY_PATHS =
        "These are too many to copy as files. Their paths were copied",
        "Son demasiados para copiarlos como archivos. Se copiaron sus rutas";
    NOT_COPIED =
        "Not copied: another program is using the clipboard. Try again",
        "No se copió: otro programa está usando el portapapeles. Inténtalo de nuevo";
    GONE = "It is no longer there", "Ya no está ahí";
    NOT_OPENED = "It could not be opened", "No se pudo abrir";
    RENAMED = "Renamed", "Nombre cambiado";
    NOT_RENAMED = "It could not be renamed", "No se pudo cambiar el nombre";
    EXISTS = "There is already something with this name", "Ya hay algo con este nombre";
    NOT_ALLOWED = "Windows doesn't allow changes here", "Windows no permite cambios aquí";
    IN_USE = "Another program is using it", "Otro programa lo está usando";
    BAD_NAME =
        "A name can't be empty or have any of these: \\ / : * ? \" < > |",
        "Un nombre no puede estar vacío ni contener: \\ / : * ? \" < > |";
    ONLY_A_LIST =
        "This comes from a file list, so it can't be changed here",
        "Viene de una lista de archivos y no se puede cambiar aquí";
    ONLY_IN_ARCHIVE =
        "This is inside an archive, so it can't be changed here",
        "Está dentro de un archivo comprimido y no se puede cambiar aquí";
    WHOLE_DRIVE = "This doesn't work for a whole drive", "Esto no funciona con una unidad entera";
    DELETE_TEXT =
        "You can get them back from there. Folders go with everything in them.",
        "Desde ahí se pueden recuperar. Las carpetas van con todo lo que contienen.";
    NOT_DELETED = "Not everything could be deleted", "No se pudo eliminar todo";
    NOTHING_TO_SAVE = "There are no results to save", "No hay resultados que guardar";
    NOT_WRITTEN = "The file could not be written", "No se pudo escribir el archivo";
    SAVE_ANYWAY = "Save these names?", "¿Guardar estos nombres?";
    SAVE_NAME = "FindR results", "Resultados de FindR";
    /// In the order of `save::Kind::ALL`.
    SAVE_KINDS =
        "Text, paths only (*.txt)|*.txt|Table for Excel (*.csv)|*.csv|Web page (*.html)|*.html|FindR list (*.findr)|*.findr",
        "Texto, solo rutas (*.txt)|*.txt|Tabla para Excel (*.csv)|*.csv|Página web (*.html)|*.html|Lista de FindR (*.findr)|*.findr";
    ALREADY = "This is already searched or on the list", "Ya se busca ahí o ya está en la lista";
    NOT_CONNECTED = "Not connected", "Sin conexión";
    READING_IT = "Being read", "Leyendo";
    TOO_MANY = "too many places, 15 is the most", "demasiados lugares, el máximo es 15";
}

pub mod pick {
    use super::*;

    words! {
        EXCLUDE = "Name or path of a folder to leave out", "Nombre o ruta de una carpeta que excluir";
        FOLDER = "Path of a folder, or choose a drive", "Ruta de una carpeta, o elige una unidad";
        LIST = "Name or path of a file list", "Nombre o ruta de una lista de archivos";
        UP = "You are here. Press to go one level up", "Estás aquí. Pulsa para subir un nivel";
        CHOOSE = "Choose", "Elegir";
        NOT_OPENED = "This folder can't be opened", "No se puede abrir esta carpeta";
        NO_DRIVES =
            "No other drives are connected. For a network folder type its path, like \\\\server\\folder",
            "No hay otras unidades conectadas. Para una carpeta de red, escribe su ruta, como \\\\servidor\\carpeta";
    }
    pub fn every(name: &str) -> String {
        if spanish() {
            return format!("Todas las carpetas llamadas «{name}»");
        }
        format!("All folders named \u{201C}{name}\u{201D}")
    }
    pub fn every_note(n: usize) -> String {
        if spanish() {
            return format!("{} ahora, y las nuevas después", if n == 1 { "1 carpeta".to_string() } else { format!("{} carpetas", number(n)) });
        }
        format!("{} now, and new ones later", if n == 1 { "1 folder".to_string() } else { format!("{} folders", number(n)) })
    }
    words! {
        HINT = "Enter opens a folder, Ctrl+Enter chooses it", "Enter abre una carpeta, Ctrl+Enter la elige";
        HINT_LIST = "Enter chooses a list or opens a folder", "Enter elige una lista o abre una carpeta";
    }
}

pub mod filters {
    use super::*;

    words! {
        KIND = "Kind", "Tipo";
        ANY_KIND = "Any kind", "Cualquier tipo";
        FOLDERS = "Folders", "Carpetas";
        DOCUMENTS = "Documents", "Documentos";
        PICTURES = "Pictures", "Imágenes";
        MUSIC = "Music", "Música";
        VIDEOS = "Videos", "Vídeos";
        ARCHIVES = "Archives", "Comprimidos";
        PROGRAMS = "Programs", "Programas";
        DATE = "Date", "Fecha";
        ANY_DATE = "Any date", "Cualquier fecha";
        TODAY = "Today", "Hoy";
        YESTERDAY = "Yesterday", "Ayer";
        WEEK = "Last 7 days", "Últimos 7 días";
        MONTH = "Last 30 days", "Últimos 30 días";
        YEAR = "Last 365 days", "Últimos 365 días";
        SIZE = "Size", "Tamaño";
        ANY_SIZE = "Any size", "Cualquier tamaño";
        EMPTY = "Empty files and folders", "Archivos y carpetas vacíos";
        UNDER_1_MB = "Under 1 MB", "Menos de 1 MB";
        OVER_10_MB = "Over 10 MB", "Más de 10 MB";
        OVER_100_MB = "Over 100 MB", "Más de 100 MB";
        OVER_1_GB = "Over 1 GB", "Más de 1 GB";
        MATCH = "Match", "Afinar";
        CAPITALS = "Capital letters", "Mayúsculas";
        ACCENTS = "Accents", "Acentos";
        NEAR = "Words close together", "Palabras cercanas";
        COPIES = "Only files with copies", "Solo archivos con copias";
    }
}

pub mod settings {
    use super::*;

    words! {
        KEYS = "Opening", "Abrir";
        AUTOSTART = "Start with Windows", "Iniciar con Windows";
        AUTOSTART_NOTE =
            "Without a window, so that the shortcut works at once",
            "Sin ventana, para que el atajo funcione enseguida";
        SHORTCUT = "Shortcut that opens FindR", "Atajo que abre FindR";
        CLOSE = "Close after opening a file", "Cerrar al abrir un archivo";
        CLOSE_NOTE = "Only the window. The shortcut opens it again", "Solo la ventana. El atajo la abre de nuevo";
        REMEMBER = "Show opened files first", "Mostrar primero los archivos abiertos";
        REMEMBER_NOTE =
            "Up to 3 files you opened before, when they fit the search",
            "Hasta 3 que abriste antes, si coinciden con la búsqueda";
        FORGET = "Forget opened files", "Olvidar los archivos abiertos";
        LEFT_OUT = "Left out", "Excluidas";
        ADD_EXCLUDE = "Leave out a folder", "Excluir una carpeta";
        ADD_EXCLUDE_NOTE =
            "It is not found, with everything in it. Saves memory, too",
            "No aparece, ni nada de lo que contiene. También ahorra memoria";
        EVERYWHERE = "All folders with this name", "Todas las carpetas con este nombre";
        PLACES = "More places", "Más lugares";
        ADD_FOLDER = "Add a folder or drive", "Añadir una carpeta o unidad";
        ADD_FOLDER_NOTE =
            "On USB, network or encrypted drives. Built-in NTFS drives are searched anyway",
            "En unidades USB, de red o cifradas. En las unidades NTFS internas ya se busca";
        DAILY = "Read them again every night", "Leerlas de nuevo cada noche";
        DAILY_NOTE =
            "At 3:00. For drives that don't tell when files change",
            "A las 3:00. Para unidades que no avisan de los cambios";
        LISTS = "File lists", "Listas de archivos";
        ADD_LIST = "Add a file list", "Añadir una lista de archivos";
        ADD_LIST_NOTE =
            "A .findr list, or .efu from Everything. For drives that are not connected",
            "Una lista .findr, o .efu de Everything. Para unidades que no están conectadas";
        MORE = "Settings file", "Archivo de configuración";
        EXPORT = "Export settings", "Exportar configuración";
        EXPORT_NOTE =
            "As a text file, to keep or for another PC. It names the folders listed here",
            "Como archivo de texto, para guardarla o para otro PC. Incluye las rutas de estas carpetas";
        IMPORT = "Import settings", "Importar configuración";
        IMPORT_NOTE = "They take the place of all the settings here", "Sustituye toda la configuración actual";
        FILES = "Text file (*.txt)|*.txt|All files|*.*|", "Archivo de texto (*.txt)|*.txt|Todos los archivos|*.*|";
        FILE = "Open settings file", "Abrir archivo de configuración";
        FILE_NOTE =
            "What you change in it counts when this page is opened again",
            "Lo que cambies en él vale al abrir de nuevo esta página";
        ABOUT = "About", "Acerca de";
        UPDATES = "Check for updates", "Buscar actualizaciones";
        SOURCE = "Source code on GitHub", "Código fuente en GitHub";
        REMOVE = "Remove", "Quitar";
        ON = "on", "activado";
        OFF = "off", "desactivado";
    }

    pub fn forget_note(n: usize) -> String {
        if spanish() {
            let n = if n == 1 { "1 recordado".to_string() } else { format!("{n} recordados") };
            return format!("{n}, solo en este PC y cifrados");
        }
        let n = if n == 1 { "1 is".to_string() } else { format!("{n} are") };
        format!("{n} remembered, only on this PC and encrypted")
    }

    pub fn updates_note(version: &str) -> String {
        if spanish() {
            return format!("Versión {version}. Haz clic para ver la más reciente");
        }
        format!("Running version {version}. Click to see the latest release")
    }
}

pub fn update(old: Option<&str>, new: &str) -> String {
    if spanish() {
        let old = old.map_or("Hay otra versión instalada".to_string(), |v| format!("Está instalada la versión {v}"));
        return format!("{old}, esta es la versión {new}. Windows pide permisos de administrador. Tu configuración se conserva.");
    }
    let old = old.map_or("Another version is installed".to_string(), |v| format!("Version {v} is installed"));
    format!("{old}, this is version {new}. Windows asks for admin rights. Your settings stay.")
}
pub fn drag_fewer(most: usize) -> String {
    if spanish() {
        return format!("No más de {} a la vez. Copiar y pegar funciona con más", number(most));
    }
    format!("Not more than {} at once. Copy and paste works with more", number(most))
}
pub fn names(n: usize) -> String {
    if spanish() {
        return if n == 1 { "1 nombre".to_string() } else { format!("{} nombres", number(n)) };
    }
    if n == 1 { "1 name".to_string() } else { format!("{} names", number(n)) }
}
pub fn cant_read(why: &str) -> String {
    format!("{} ({})", pick("Can't be read", "No se puede leer"), reason(why))
}
pub fn removed(what: &str) -> String {
    format!("{}: {what}", pick("Removed", "Quitado"))
}
pub fn delete_many(n: usize) -> String {
    if spanish() {
        return format!("¿Mover {} elementos a la papelera de reciclaje?", number(n));
    }
    format!("Move {} items to the recycle bin?", number(n))
}
pub fn deleted(n: usize) -> String {
    if spanish() {
        return if n == 1 {
            "Movido a la papelera de reciclaje".to_string()
        } else {
            format!("{} elementos movidos a la papelera de reciclaje", number(n))
        };
    }
    if n == 1 { "Moved to the recycle bin".to_string() } else { format!("{} items moved to the recycle bin", number(n)) }
}
pub fn saved(n: usize) -> String {
    format!("{}, {}", pick("Saved", "Guardado"), names(n))
}
pub fn save_private(places: &str) -> String {
    if spanish() {
        return format!("Algunos son de {places}. Si es una unidad cifrada, quien tenga el archivo guardado podrá leerlos.");
    }
    format!("Some are from {places}. If that is an encrypted drive, everyone who has the saved file can read them.")
}

/// For saved files: a form that sorts and that Excel reads as a date.
pub fn sortable_date(seconds: u32) -> String {
    if seconds == 0 {
        return String::new();
    }
    let t = local(seconds);
    format!("{}-{:02}-{:02} {:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

words! {
    NOT_SAVED = "The settings could not be saved", "No se pudo guardar la configuración";
    EXPORTED = "Settings exported", "Configuración exportada";
    IMPORTED = "Settings imported", "Configuración importada";
    NOT_IMPORTED =
        "This is not a settings file of FindR. Nothing was changed",
        "No es un archivo de configuración de FindR. No se cambió nada";
}

/// With the day, so that older copies stay.
pub fn export_name() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
    format!("findr-settings_{}.txt", sortable_date(now).split(' ').next().unwrap_or(""))
}
pub fn imported_without_keys(taken: &str) -> String {
    if spanish() {
        return format!("Configuración importada, pero otro programa usa {taken}. Se mantiene tu atajo anterior");
    }
    format!("Settings imported, but {taken} is used by another program. Your old shortcut stays")
}

pub fn press_new(old: &str) -> String {
    if spanish() {
        return format!("Pulsa las teclas nuevas, o Esc para mantener {old}");
    }
    format!("Press the new keys, or Esc to keep {old}")
}
pub fn new_shortcut(s: &str) -> String {
    if spanish() {
        return format!("Ahora FindR se abre con {s}");
    }
    format!("FindR now opens with {s}")
}
pub fn taken(s: &str) -> String {
    if spanish() {
        return format!("Otro programa usa {s}. Elige otras teclas en la configuración.");
    }
    format!("{s} is used by another program. Choose other keys in the settings.")
}
pub fn not_usable() -> String {
    pick("Use Ctrl, Alt or the Windows key with another key", "Usa Ctrl, Alt o la tecla Windows junto con otra tecla").to_string()
}
pub fn drive_failed(drive: &str, why: &str) -> String {
    if spanish() {
        return format!("No se puede leer {drive} ({})", reason(why));
    }
    format!("{drive} can't be read ({why})")
}

/// Why a place can't be read comes from the service, which speaks English. Windows adds its own words in its language.
fn reason(why: &str) -> String {
    const SPANISH: [(&str, &str); 10] = [
        ("opening the drive", "al abrir la unidad"),
        ("opening the change journal", "al abrir el registro de cambios"),
        ("turning on the change journal", "al activar el registro de cambios"),
        ("reading the file table", "al leer la tabla de archivos"),
        ("reading the change journal", "al leer el registro de cambios"),
        ("reading changed files", "al leer los archivos cambiados"),
        ("following changes", "al seguir los cambios"),
        ("the other end of the pipe is not the FindR service", "no responde el servicio de FindR"),
        ("the service sent something unreadable", "el servicio envió datos ilegibles"),
        ("this is not a file list", "no es una lista de archivos"),
    ];
    let known = SPANISH.iter().filter(|_| spanish()).find_map(|(en, es)| Some((es, why.strip_prefix(en)?)));
    known.map_or(why.to_string(), |(es, rest)| format!("{es}{rest}"))
}

/// Between thousands, and before the part of a whole. In Spanish that differs from country to country, so the region
/// that is set in Windows decides.
fn marks() -> (String, String) {
    if !spanish() {
        return (",".into(), ".".into());
    }
    const DECIMAL: u32 = 0xE;
    const THOUSAND: u32 = 0xF;
    let ask = |what: u32, usual: &str| {
        let mut s = [0u16; 8];
        let n = unsafe { GetLocaleInfoEx(std::ptr::null(), what, s.as_mut_ptr(), 8) };
        if n < 2 { usual.to_string() } else { String::from_utf16_lossy(&s[..n as usize - 1]) }
    };
    (ask(THOUSAND, "."), ask(DECIMAL, ","))
}

pub fn number(n: usize) -> String {
    let d = n.to_string();
    let marks = marks();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push_str(&marks.0);
        }
        out.push(c);
    }
    out
}

pub fn results(n: usize, selected: usize) -> String {
    if spanish() {
        let all = if n == 1 { "1 resultado".to_string() } else { format!("{} resultados", number(n)) };
        return if selected > 1 { format!("{all}, {} seleccionados", number(selected)) } else { all };
    }
    let all = if n == 1 { "1 result".to_string() } else { format!("{} results", number(n)) };
    if selected > 1 {
        format!("{all}, {} selected", number(selected))
    } else {
        all
    }
}

pub fn progress(done: usize, total: usize) -> String {
    format!("{} {} {} {}", pick("Read", "Leídos"), number(done), pick("of", "de"), number(total))
}

/// `problems`: counted in the order of `reader::Problem`.
pub fn not_read(problems: &[u32]) -> String {
    const WHY: [&str; 7] = ["", "with a password", "without text", "of an unknown kind", "too large", "damaged", "not opened"];
    const ONE: [&str; 7] = ["", "con contraseña", "sin texto", "de tipo desconocido", "demasiado grande", "dañado", "sin abrir"];
    const MORE: [&str; 7] = ["", "con contraseña", "sin texto", "de tipo desconocido", "demasiado grandes", "dañados", "sin abrir"];
    let why = |i: usize| match (spanish(), problems[i]) {
        (false, _) => WHY[i],
        (true, 1) => ONE[i],
        (true, _) => MORE[i],
    };
    let all: u32 = problems.iter().skip(1).sum();
    if all == 0 {
        return String::new();
    }
    let parts: Vec<String> = (1..WHY.len())
        .filter(|&i| problems[i] > 0)
        .map(|i| format!("{} {}", number(problems[i] as usize), why(i)))
        .collect();
    format!("{}: {}", pick("Not read", "Sin leer"), parts.join(", "))
}

pub fn too_many(n: usize) -> String {
    format!("{} {}", pick("Stopped after", "Detenido tras"), number(n))
}

pub fn size(b: u64) -> String {
    let one = |n: f64| format!("{n:.1}").replace('.', &marks().1);
    match b {
        0..1_000 => format!("{b} B"),
        1_000..999_500 => format!("{} kB", (b + 500) / 1000),
        999_500..999_950_000 => format!("{} MB", one(b as f64 / 1e6)),
        999_950_000..999_950_000_000 => format!("{} GB", one(b as f64 / 1e9)),
        _ => format!("{} TB", one(b as f64 / 1e12)),
    }
}

/// Seconds since 1970 in the time of this place.
pub fn local(seconds: u32) -> Time {
    let t = (seconds as u64 + 11_644_473_600) * 10_000_000;
    let (mut utc, mut here) = (Time::default(), Time::default());
    unsafe {
        FileTimeToSystemTime(&t, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut here);
    }
    here
}

pub fn now() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32)
}

pub fn date(seconds: u32, now: u32) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    const MESES: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
    if seconds == 0 {
        return String::new();
    }
    let t = local(seconds);
    let day = |t: &Time| (t.year, t.month, t.day);
    let time = format!("{:02}:{:02}", t.hour, t.minute);
    if day(&t) == day(&local(now)) {
        format!("{} · {time}", pick("Today", "Hoy"))
    } else if day(&t) == day(&local(now.saturating_sub(86_400))) {
        format!("{} · {time}", pick("Yesterday", "Ayer"))
    } else {
        format!("{} {} {} · {time}", t.day, if spanish() { MESES } else { MONTHS }[(t.month as usize + 11) % 12], t.year)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_in_spanish() {
        findr_core::lang::choose(true);
        let (thousand, decimal) = marks();
        assert_eq!(results(1, 1), "1 resultado");
        assert_eq!(results(2481, 3), format!("2{thousand}481 resultados, 3 seleccionados"));
        assert_eq!(size(14_100_000_000), format!("14{decimal}1 GB"));
        assert_eq!(not_read(&[0, 2, 0, 0, 0, 1, 0]), "Sin leer: 2 con contraseña, 1 dañado");
        assert_eq!(cant_read("opening the drive: 5"), "No se puede leer (al abrir la unidad: 5)");
        let now = now();
        assert!(date(now, now).starts_with("Hoy · ") && date(1_763_730_000, now).contains(" nov 2025 · "));
        // the same number of kinds and endings in both, or the wrong kind would be saved
        let kinds = |s: &str| s.split('|').skip(1).step_by(2).map(str::to_string).collect::<Vec<_>>();
        let spanish = [SAVE_KINDS(), settings::FILES()].map(kinds);
        findr_core::lang::choose(false);
        assert_eq!(spanish, [SAVE_KINDS(), settings::FILES()].map(kinds));
    }

    #[test]
    fn written_as_people_read_it() {
        findr_core::lang::choose(false);
        assert_eq!(number(0), "0");
        assert_eq!(number(999), "999");
        assert_eq!(number(1_234_567), "1,234,567");
        assert_eq!(results(1, 1), "1 result");
        assert_eq!(results(2481, 3), "2,481 results, 3 selected");
        let s: Vec<_> = [0, 999, 1000, 5_400, 999_499, 999_500, 393_000_000, 999_950_000, 14_100_000_000].map(size).into();
        assert_eq!(s, ["0 B", "999 B", "1 kB", "5 kB", "999 kB", "1.0 MB", "393.0 MB", "1.0 GB", "14.1 GB"]);
        let now = now();
        assert!(date(now, now).starts_with("Today · "));
        assert!(date(now - 86_400, now).starts_with("Yesterday · "));
        assert!(date(1_763_730_000, now).ends_with(" · ".to_owned().as_str()) || date(1_763_730_000, now).contains(" Nov 2025 · "));
    }
}
