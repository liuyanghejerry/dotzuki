document.documentElement.classList.add("has-js");

const nav = document.querySelector(".main-nav");
const menu = document.querySelector(".menu-toggle");
menu.hidden = false;

function setMenuOpen(open) {
  nav.classList.toggle("open", open);
  menu.setAttribute("aria-expanded", String(open));
  menu.setAttribute("aria-label", open ? "关闭导航" : "打开导航");
  menu.querySelector("use").setAttribute("href", open ? "#i-close" : "#i-menu");
}

menu.addEventListener("click", () => setMenuOpen(!nav.classList.contains("open")));
nav.addEventListener("click", () => setMenuOpen(false));
document.addEventListener("pointerdown", (event) => {
  if (nav.classList.contains("open") && !event.target.closest(".site-header")) setMenuOpen(false);
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && nav.classList.contains("open")) {
    setMenuOpen(false);
    menu.focus();
  }
});
matchMedia("(min-width: 721px)").addEventListener("change", () => setMenuOpen(false));

if ("IntersectionObserver" in window) {
  const links = [...nav.querySelectorAll('a[href^="#"]')];
  const visible = new Set();
  const sections = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      if (entry.isIntersecting) visible.add(entry.target.id);
      else visible.delete(entry.target.id);
    }
    const current = links.find((link) => visible.has(link.hash.slice(1)));
    for (const link of links) {
      if (link === current) link.setAttribute("aria-current", "location");
      else link.removeAttribute("aria-current");
    }
  }, { rootMargin: "-12% 0px -40% 0px" });
  for (const link of links) sections.observe(document.querySelector(link.hash));
}

const editor = document.querySelector(".editor-code");
const lines = new Map([...editor.querySelectorAll("[data-line]")].map((line) => [line.dataset.line, line]));
const dialogue = document.getElementById("dialogue");
const choices = document.querySelector(".scene-choices");
const replay = document.querySelector(".replay");
const languages = document.querySelector(".language-switch");
const branchButtons = [...choices.querySelectorAll("[data-branch]")];
let locale = "zh-CN";
let branch = "";

// The marked @t literals in the copyable DSL also supply the preview text.
function lineText(key) {
  return JSON.parse(lines.get(key).querySelector('[lang="' + locale + '"]').textContent);
}

function renderDialogue(revealLine = false) {
  const key = branch ? branch + "-reply" : "intro";
  dialogue.lang = locale;
  dialogue.textContent = lineText(key);
  choices.lang = locale;
  choices.hidden = Boolean(branch);
  replay.hidden = !branch;
  replay.lang = locale;
  replay.querySelector("span").textContent = locale === "en" ? "Choose again" : "重新选择";
  for (const button of branchButtons) button.textContent = lineText(button.dataset.branch);
  for (const button of languages.querySelectorAll("button")) {
    button.setAttribute("aria-pressed", String(button.dataset.locale === locale));
  }
  for (const [name, line] of lines) line.classList.toggle("selected", name === key);
  if (revealLine) {
    const offset = lines.get(key).getBoundingClientRect().top - editor.getBoundingClientRect().top;
    editor.scrollTop += offset - editor.clientHeight / 2;
  }
}

for (const button of branchButtons) {
  button.addEventListener("click", () => {
    branch = button.dataset.branch;
    renderDialogue(true);
    replay.focus({ preventScroll: true });
  });
}
replay.addEventListener("click", () => {
  branch = "";
  renderDialogue(true);
  branchButtons[0].focus({ preventScroll: true });
});
for (const button of languages.querySelectorAll("button")) {
  button.addEventListener("click", () => {
    locale = button.dataset.locale;
    renderDialogue();
  });
}
languages.hidden = false;
renderDialogue();

const notice = document.getElementById("notice");
let noticeTimer;

function selectCode(code) {
  const range = document.createRange();
  range.selectNodeContents(code);
  const selection = getSelection();
  selection.removeAllRanges();
  selection.addRange(range);
}

async function copyCode(code) {
  if (navigator.clipboard && window.isSecureContext) {
    try {
      await navigator.clipboard.writeText(code.textContent);
      return true;
    } catch {
      // Local files and embedded previews may grant only selection-based copy.
    }
  }
  selectCode(code);
  try {
    if (!document.execCommand("copy")) return false;
    getSelection().removeAllRanges();
    return true;
  } catch {
    return false;
  }
}

for (const button of document.querySelectorAll("[data-copy]")) {
  button.hidden = false;
  let iconTimer;
  button.addEventListener("click", async () => {
    const code = document.getElementById(button.dataset.copy);
    const copied = await copyCode(code);
    const label = code.id === "scene-source" ? "场景源码" : "快速开始命令";
    notice.textContent = copied ? "已复制" + label : "已选中" + label + "，请使用系统复制功能。";
    const icon = button.querySelector("use");
    icon.setAttribute("href", copied ? "#i-check" : "#i-copy");
    clearTimeout(iconTimer);
    clearTimeout(noticeTimer);
    iconTimer = setTimeout(() => icon.setAttribute("href", "#i-copy"), 2000);
    noticeTimer = setTimeout(() => { notice.textContent = ""; }, 3000);
  });
}
