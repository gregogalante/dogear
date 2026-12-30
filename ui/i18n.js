// English source strings are the keys; only translations live here.
const ITALIAN = {
  "Add books": "Aggiungi libri",
  "Eject": "Espelli",
  "Dismiss": "Chiudi",
  "Connect your Kobo": "Collega il tuo Kobo",
  "Plug it in via USB and tap “Connect” on its screen.": "Collegalo via USB e tocca “Connetti” sul suo schermo.",
  "Search title or author": "Cerca titolo o autore",
  "Filter books": "Filtra libri",
  "No books match.": "Nessun libro trovato.",
  "Edit book": "Modifica libro",
  "Use suggestion": "Usa suggerimento",
  "Cancel": "Annulla",
  "Save": "Salva",
  "Add to Kobo": "Aggiungi al Kobo",
  "Check the details before copying. Your original files are not changed.": "Controlla i dati prima di copiare. I file originali non vengono modificati.",
  "Copy to Kobo": "Copia sul Kobo",
  "Title": "Titolo",
  "Authors": "Autori",
  "Separate with commas": "Separati da virgole",
  "Language": "Lingua",
  "Drop EPUB files to add them": "Rilascia gli EPUB per aggiungerli",
  "All": "Tutti",
  "Unread": "Da leggere",
  "Reading": "In lettura",
  "Finished": "Finiti",
  "To tidy": "Da sistemare",
  "New": "Nuovo",
  "Unreadable": "Illeggibile",
  "Untitled": "Senza titolo",
  "Unknown author": "Autore sconosciuto",
  "No Kobo connected": "Nessun Kobo collegato",
  "{books} books · {free} GB free of {total}": "{books} libri · {free} GB liberi su {total}",
  "Reading the library…": "Lettura della libreria…",
  "Saving. Do not unplug the Kobo…": "Salvataggio. Non scollegare il Kobo…",
  "Copying {n} of {total}. Do not unplug the Kobo…": "Copia {n} di {total}. Non scollegare il Kobo…",
  "Checking the files…": "Controllo dei file…",
  "Ejecting…": "Espulsione…",
  "Safe to unplug.": "Puoi scollegare il Kobo.",
  "Collections": "Collezioni",
  "Collection": "Collezione",
  "All collections": "Tutte le collezioni",
  "Create the first collection on the Kobo, then reconnect it: Dogear will manage them from here.": "Crea la prima collezione sul Kobo, poi ricollegalo: da qui in avanti Dogear potrà gestirle.",
  "Books": "Libri",
  "1 book": "1 libro",
  "{n} books": "{n} libri",
  "1 selected": "1 selezionato",
  "{n} selected": "{n} selezionati",
  "A book can be in one collection only: choosing it here moves it.": "Un libro può stare in una sola collezione: se lo scegli qui, si sposta.",
  "Moves here from {collections}": "Si sposta qui da {collections}",
  "New collection": "Nuova collezione",
  "Edit collection": "Modifica collezione",
  "Close": "Chiudi",
  "Name": "Nome",
  "Delete": "Elimina",
  "Confirm delete": "Conferma eliminazione",
  "Mac copy": "Copia sul Mac",
  "Copy on this Mac": "Copia su questo Mac",
  "Choose a folder and Dogear keeps a copy of every book there, updated whenever the Kobo is connected. Books you remove from the Kobo stay in the folder. Reading progress and collections are not included.": "Scegli una cartella: Dogear ci tiene una copia di ogni libro, aggiornata ogni volta che colleghi il Kobo. I libri che togli dal Kobo restano nella cartella. Progressi di lettura e collezioni non sono inclusi.",
  "Choose folder": "Scegli cartella",
  "Change folder": "Cambia cartella",
  "Stop copying": "Interrompi copia",
  "Books in the folder but not on the Kobo: {n}": "Libri nella cartella ma non sul Kobo: {n}",
  "Copying the books to this Mac…": "Copia dei libri su questo Mac…",
  "copied to this Mac": "copiati su questo Mac",
  "copy on this Mac incomplete": "copia su questo Mac incompleta",
  "Not copied to this Mac: {name}. {error}": "Non copiato su questo Mac: {name}. {error}",
  "Choose the books to add": "Scegli i libri da aggiungere",
  "Similar book already on the Kobo: {title}": "Libro simile già sul Kobo: {title}",
  "Include": "Includi",
  "Only EPUB files can be added.": "Si possono aggiungere solo file EPUB.",
  "Added: {n}. Eject the Kobo to see them in its library.": "Aggiunti: {n}. Espelli il Kobo per vederli nella sua libreria.",
};

const italian = navigator.language.toLowerCase().startsWith("it");

function t(text, values = {}) {
  const translated = (italian && ITALIAN[text]) || text;
  return translated.replace(/\{(\w+)\}/g, (_, name) => values[name]);
}

function translate(root) {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const text = walker.currentNode.data.trim();
    if (text) walker.currentNode.data = t(text);
  }
  for (const name of ["placeholder", "aria-label"]) {
    for (const element of root.querySelectorAll(`[${name}]`)) {
      element.setAttribute(name, t(element.getAttribute(name)));
    }
  }
}
