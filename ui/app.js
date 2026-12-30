const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (selector, root = document) => root.querySelector(selector);

const POLL_MS = 2000;
const FILTERS = {
  "All": () => true,
  "Unread": (book) => !book.finished && !book.percent_read,
  "Reading": (book) => !book.finished && book.percent_read > 0,
  "Finished": (book) => book.finished,
  "To tidy": (book) => book.suggestion,
};

let library = null;
let filter = "All";
let working = false;
let editing = null;
let collectionFilter = "";
let copies = null; // Report of the last copy to the Mac
const covers = new Map();

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function notify(text, isError = false) {
  $("#message").hidden = !text;
  $("#message").classList.toggle("error", isError);
  $("#message span").textContent = text;
}

/** Runs one device operation at a time, with a blocking progress label. */
async function run(label, action) {
  if (working) return;
  working = true;
  notify("");
  showProgress(label);
  try {
    return await action();
  } catch (error) {
    notify(String(error), true);
  } finally {
    working = false;
    $("#busy").hidden = true;
  }
}

function showProgress(text) {
  // The top layer would otherwise cover it while a dialog is open.
  ($("dialog[open]") ?? document.body).append($("#busy"));
  $("#busy").textContent = text;
  $("#busy").hidden = false;
}

// Library

async function refresh() {
  library = await invoke("load_library");
  render();
  await copyToMac();
}

/** The device operation already succeeded: a failure here is only reported. */
async function copyToMac() {
  copies = null;
  if (library.copy_folder) {
    showProgress(t("Copying the books to this Mac…"));
    try {
      copies = await invoke("copy_books");
    } catch (error) {
      copies = { failed: [{ path: library.copy_folder, error }], only_here: [] };
    }
    const [failure] = copies.failed;
    if (failure) notify(t("Not copied to this Mac: {name}. {error}", { name: failure.path, error: failure.error }), true);
  }
  render();
}

function disconnect() {
  library = copies = null;
  document.querySelectorAll("dialog[open]").forEach((dialog) => dialog.close());
  covers.forEach((cover) => cover.then((url) => url && URL.revokeObjectURL(url)));
  covers.clear();
  render();
}

function render() {
  const connected = Boolean(library);
  $("#empty").hidden = connected;
  $("#library").hidden = $("#actions").hidden = !connected;
  if (!connected) {
    $("#device").textContent = t("No Kobo connected");
    return;
  }
  const gigabytes = (bytes) => (bytes / 1e9).toLocaleString(undefined, { maximumFractionDigits: 1 });
  const summary = t("{books} books · {free} GB free of {total}", {
    books: library.books.length,
    free: gigabytes(library.free),
    total: gigabytes(library.total),
  });
  const copyState = copies && t(copies.failed.length ? "copy on this Mac incomplete" : "copied to this Mac");
  $("#device").textContent = [summary, copyState].filter(Boolean).join(" · ");
  renderCollectionFilter();
  renderFilters();
  renderBooks();
}

function renderFilters() {
  $("#filters").replaceChildren(...Object.entries(FILTERS).map(([name, matches]) => {
    const button = element("button", "", `${t(name)} ${library.books.filter(matches).length}`);
    button.setAttribute("aria-pressed", name === filter);
    button.onclick = () => { filter = name; render(); };
    return button;
  }));
}

function renderCollectionFilter() {
  const { items } = library.collections;
  if (!items.some(({ name }) => name === collectionFilter)) collectionFilter = "";
  const select = $("#collection-filter");
  select.hidden = !items.length;
  select.replaceChildren(new Option(t("All collections"), ""), ...items.map(({ name }) => new Option(name, name)));
  select.value = collectionFilter;
}

const matchesSearch = (book, query) => [book.metadata.title, ...book.metadata.authors, book.path]
  .join(" ").toLowerCase().includes(query.trim().toLowerCase());

function renderBooks() {
  const collection = library.collections.items.find(({ name }) => name === collectionFilter);
  const visible = library.books.filter((book) => FILTERS[filter](book)
    && (!collection || collection.books.includes(book.path))
    && matchesSearch(book, $("#search").value));
  $("#books").replaceChildren(...visible.map(bookCard));
  $("#no-results").hidden = visible.length > 0;
}

function bookCard(book) {
  const card = element("button", "book");
  const title = book.metadata.title || t("Untitled");
  const cover = coverOf(book);
  const badge = book.error ? "Unreadable" : book.pending_import ? "New" : book.suggestion ? "To tidy" : "";
  card.append(cover);
  card.append(
    element("strong", "", title),
    element("span", "author", book.metadata.authors.join(", ") || t("Unknown author")),
  );
  const collections = collectionsOf(book);
  if (collections.length) card.append(element("span", "in-collection", collections.join(", ")));
  if (book.percent_read > 0 && !book.finished) {
    const progress = element("progress");
    progress.max = 100;
    progress.value = book.percent_read;
    card.append(progress);
  }
  if (badge) card.append(element("span", "badge", t(badge)));
  card.disabled = Boolean(book.error);
  card.title = book.error ?? title;
  card.onclick = () => openEditor(book);
  const item = element("li");
  item.append(card);
  return item;
}

/** One at most from Dogear, but the Kobo itself allows more. */
const collectionsOf = (book) => library.collections.items
  .filter(({ books }) => books.includes(book.path)).map(({ name }) => name);

function coverOf(book) {
  const cover = element("div", "cover", book.metadata.title || t("Untitled"));
  if (!book.error) showCover(book.path, cover);
  return cover;
}

async function showCover(path, target) {
  if (!covers.has(path)) {
    covers.set(path, invoke("cover", { path })
      .then((bytes) => (bytes.byteLength ? URL.createObjectURL(new Blob([bytes])) : null))
      .catch(() => null));
  }
  const url = await covers.get(path);
  if (!url) return;
  const image = element("img");
  image.alt = "";
  image.onload = () => target.replaceChildren(image);
  image.src = url;
}

// Metadata fields, shared by the editor and the importer

function createFields(metadata) {
  const fields = element("div", "fields");
  fields.append($("#fields").content.cloneNode(true));
  translate(fields);
  fillFields(fields, metadata);
  return fields;
}

function fillFields(fields, metadata) {
  $("[name=title]", fields).value = metadata.title;
  $("[name=authors]", fields).value = metadata.authors.join(", ");
  $("[name=language]", fields).value = metadata.language;
}

/** Same whitespace rules as the backend, which compares after writing. */
function readFields(fields) {
  const clean = (text) => text.split(/\s+/).filter(Boolean).join(" ");
  const value = (name) => clean($(`[name=${name}]`, fields).value);
  return {
    title: value("title"),
    authors: value("authors").split(";").map(clean).filter(Boolean),
    language: value("language"),
  };
}

// Editor

function openEditor(book) {
  if (working) return;
  editing = book;
  $("#editor .fields").replaceWith(createFields(book.metadata));
  $("#editor .file").textContent = book.path;
  $("#editor .suggest").hidden = !book.suggestion;
  $("#editor").showModal();
}

$("#editor .suggest").onclick = () => fillFields($("#editor .fields"), editing.suggestion);

$("#editor form").onsubmit = async (event) => {
  event.preventDefault();
  const metadata = readFields($("#editor .fields"));
  await run(t("Saving. Do not unplug the Kobo…"), async () => {
    await invoke("save_metadata", { path: editing.path, metadata });
    await refresh();
  });
  $("#editor").close();
};

// Import

async function openImporter(paths) {
  const sources = paths.filter((path) => path.toLowerCase().endsWith(".epub"));
  if (!paths.length || !library || working || $("dialog[open]")) return;
  if (!sources.length) return notify(t("Only EPUB files can be added."), true);
  const inspected = await run(t("Checking the files…"), () => invoke("inspect_books", { sources }));
  if (!inspected) return;
  $("#importer ol").replaceChildren(...inspected.map(importRow));
  updateImportButton();
  $("#importer").showModal();
}

function importRow({ name, candidate, error }) {
  const row = element("li");
  if (!candidate) {
    row.append(element("strong", "", name), element("p", "warning", error));
    return row;
  }
  const label = element("label", "include");
  const include = element("input");
  include.type = "checkbox";
  include.checked = !candidate.duplicate_of;
  label.append(include, element("strong", "", name));
  row.append(label);
  if (candidate.duplicate_of) {
    row.append(element("p", "warning", t("Similar book already on the Kobo: {title}", { title: candidate.duplicate_of })));
  }
  const fields = createFields(candidate.metadata);
  const sync = () => {
    fields.querySelectorAll("input").forEach((input) => { input.disabled = !include.checked; });
    updateImportButton();
  };
  include.onchange = sync;
  row.append(fields);
  row.source = candidate.source;
  sync();
  return row;
}

const selectedRows = () => [...document.querySelectorAll("#importer li")]
  .filter((row) => $(".include input", row)?.checked);

function updateImportButton() {
  $("#importer [type=submit]").disabled = !selectedRows().length;
}

$("#importer form").onsubmit = async (event) => {
  event.preventDefault();
  const rows = selectedRows();
  let added = 0;
  await run("", async () => {
    try {
      for (const row of rows) {
        showProgress(t("Copying {n} of {total}. Do not unplug the Kobo…", { n: added + 1, total: rows.length }));
        await invoke("add_book", { source: row.source, metadata: readFields($(".fields", row)) });
        $(".include input", row).checked = false;
        added += 1;
      }
    } finally {
      // Books copied before a failure must show up too.
      if (added) await refresh();
    }
  });
  $("#importer").close();
  if (added === rows.length) notify(t("Added: {n}. Eject the Kobo to see them in its library.", { n: added }));
};

// Collections

const SHELF_PREVIEW = 4;

function openCollections() {
  const { items, can_create: canCreate } = library.collections;
  $("#collections .hint").hidden = canCreate;
  $("#collections .new").disabled = !canCreate;
  $("#collections .shelves").replaceChildren(...items.map(shelfCard));
  $("#collections").showModal();
}

function shelfCard(collection) {
  const button = element("button", "shelf");
  button.type = "button";
  const preview = element("div", "preview");
  const books = library.books.filter((book) => collection.books.includes(book.path));
  for (const book of books.slice(0, SHELF_PREVIEW)) preview.append(coverOf(book));
  while (preview.children.length < SHELF_PREVIEW) preview.append(element("div", "cover empty"));
  const count = books.length;
  button.append(preview, element("strong", "", collection.name), element("span", "", count === 1 ? t("1 book") : t("{n} books", { n: count })));
  button.onclick = () => openCollection(collection);
  const item = element("li");
  item.append(button);
  return item;
}

function openCollection(collection) {
  editing = collection;
  $("#collections").close();
  const dialog = $("#collection");
  $("h2", dialog).textContent = t(collection ? "Edit collection" : "New collection");
  $("[name=name]", dialog).value = collection?.name ?? "";
  $(".search", dialog).value = "";
  $(".delete", dialog).hidden = !collection;
  $(".delete", dialog).textContent = t("Delete");
  // The Kobo must import a book before it can join a collection.
  const isMember = (book) => collection?.books.includes(book.path) ?? false;
  const books = library.books.filter((book) => !book.pending_import)
    .sort((a, b) => isMember(b) - isMember(a));
  $(".picks", dialog).replaceChildren(...books.map((book) => pickCard(book, isMember(book))));
  $(".no-picks", dialog).hidden = true;
  updateSelection();
  dialog.showModal();
  $(".picks", dialog).scrollTop = 0;
}

function pickCard(book, checked) {
  const card = element("label", "pick");
  const checkbox = element("input");
  checkbox.type = "checkbox";
  checkbox.value = book.path;
  checkbox.checked = checked;
  const title = element("strong", "", book.metadata.title || t("Untitled"));
  const caption = element("div", "caption");
  caption.append(checkbox, title);
  card.append(coverOf(book), caption, element("span", "author", book.metadata.authors.join(", ")));
  card.title = title.textContent;
  const others = collectionsOf(book).filter((name) => name !== editing?.name).join(", ");
  if (others) {
    const note = element("span", "in-collection");
    note.dataset.collections = others;
    card.append(note);
  }
  const item = element("li");
  item.book = book;
  item.append(card);
  return item;
}

function updateSelection() {
  for (const note of document.querySelectorAll("#collection .in-collection")) {
    const collections = note.dataset.collections;
    const checked = $("input", note.parentElement).checked;
    note.textContent = checked ? t("Moves here from {collections}", { collections }) : collections;
  }
  const count = document.querySelectorAll("#collection .picks input:checked").length;
  $("#collection .count").textContent = count === 1 ? t("1 selected") : t("{n} selected", { n: count });
}

/** Books on the device but not shown, such as deleted files, stay in the collection. */
function selectedBooks() {
  const boxes = [...document.querySelectorAll("#collection .picks input")];
  const shown = new Set(boxes.map((box) => box.value));
  const hidden = (editing?.books ?? []).filter((path) => !shown.has(path));
  return [...hidden, ...boxes.filter((box) => box.checked).map((box) => box.value)];
}

async function changeCollection(command, args) {
  await run(t("Saving. Do not unplug the Kobo…"), async () => {
    await invoke(command, args);
    await refresh();
  });
  $("#collection").close();
}

$("#collections-open").onclick = openCollections;
$("#collections .new").onclick = () => openCollection(null);
$("#collection-filter").onchange = ({ target }) => { collectionFilter = target.value; renderBooks(); };
$("#collection .search").oninput = ({ target }) => {
  const items = [...$("#collection .picks").children];
  for (const item of items) item.hidden = !matchesSearch(item.book, target.value);
  $("#collection .no-picks").hidden = items.some((item) => !item.hidden);
};
$("#collection .picks").onchange = updateSelection;
$("#collection form").onsubmit = (event) => {
  event.preventDefault();
  changeCollection("save_collection", {
    current: editing?.name ?? null,
    name: $("#collection [name=name]").value,
    books: selectedBooks(),
  });
};
$("#collection .delete").onclick = ({ target }) => {
  if (target.textContent !== t("Confirm delete")) {
    target.textContent = t("Confirm delete");
    return;
  }
  changeCollection("delete_collection", { name: editing.name });
};

// Copy on this Mac

function openCopies() {
  const folder = library.copy_folder;
  const onlyHere = copies?.only_here ?? [];
  $("#copies .folder").textContent = folder ?? "";
  $("#copies .stop").hidden = !folder;
  $("#copies .choose").textContent = t(folder ? "Change folder" : "Choose folder");
  $("#copies .only-here").hidden = !onlyHere.length;
  $("#copies .only-here span").textContent = t("Books in the folder but not on the Kobo: {n}", { n: onlyHere.length });
  if (!$("#copies").open) $("#copies").showModal();
}

$("#copies-open").onclick = openCopies;
$("#copies .choose").onclick = async () => {
  await run("", async () => {
    if (await invoke("pick_copy_folder", { title: t("Choose folder") })) await refresh();
  });
  if (library && $("#copies").open) openCopies();
};
$("#copies .stop").onclick = async () => {
  await run("", async () => {
    await invoke("stop_copies");
    await refresh();
  });
  if (library) openCopies();
};
$("#copies .restore").onclick = () => {
  $("#copies").close();
  openImporter(copies.only_here);
};

// Window

$("#add").onclick = async () => openImporter(await invoke("pick_books", { title: t("Choose the books to add") }));
$("#eject").onclick = () => run(t("Ejecting…"), async () => {
  await invoke("eject");
  disconnect();
  notify(t("Safe to unplug."));
});
$("#search").oninput = renderBooks;
$("#message button").onclick = () => notify("");
document.querySelectorAll("dialog").forEach((dialog) => {
  $(".cancel", dialog).onclick = () => dialog.close();
  dialog.oncancel = (event) => { if (working) event.preventDefault(); };
});

listen("tauri://drag-enter", () => { $("#drop").hidden = !library || working || Boolean($("dialog[open]")); });
listen("tauri://drag-leave", () => { $("#drop").hidden = true; });
listen("tauri://drag-drop", ({ payload }) => {
  $("#drop").hidden = true;
  openImporter(payload.paths);
});

async function poll() {
  if (!working) {
    const connected = await invoke("is_connected");
    if (connected && !library) {
      await run(t("Reading the library…"), refresh);
    } else if (!connected && library && !working) {
      disconnect();
    }
  }
  // A failed read is not retried in a tight loop: the message stays readable.
  setTimeout(poll, POLL_MS);
}

document.documentElement.lang = italian ? "it" : "en";
translate(document.body);
render();
poll();
