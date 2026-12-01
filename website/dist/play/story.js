import { playScene, sceneSource } from "./project.js";
import { storyExamples } from "./examples.js";

const form = document.getElementById("story-form");
const fields = [...form.querySelectorAll("input, textarea")];
const languageButtons = document.querySelectorAll("[data-lang]");
const exampleOptions = document.getElementById("story-examples");
const examplePrompt = document.getElementById("example-prompt");
const run = document.getElementById("run-story");
const download = document.getElementById("download-scene");
const runLabel = run.querySelector("span");
const note = document.getElementById("draft-note");
const error = document.getElementById("story-error");
const source = document.getElementById("scene-source");
const status = document.getElementById("game-status");
const canvas = document.getElementById("game-screen");
const poster = document.getElementById("game-poster");
const preview = document.getElementById("game-preview");
const line = document.getElementById("game-line");
const actions = document.getElementById("game-actions");
const hint = document.getElementById("game-hint");
const examples = storyExamples(Object.fromEntries(fields.map(field => [field.name, field.defaultValue])));
const drafts = Object.fromEntries(Object.entries(examples).map(([id, example]) =>
  [id, { zh: { ...example.zh }, en: { ...example.en } }]));
const storageKey = "dotzuki:moonvale:drafts:2";
let selected = "crossroads";
let language = "zh";
let lastRun = "";
let lastPrompt;
let runner;
let context;
let frame = 0;
let onScreen = true;
const held = new Set();

function restoreDraft(id, saved) {
  for (const lang of ["zh", "en"]) {
    for (const field of fields) {
      const value = saved?.[lang]?.[field.name];
      if (typeof value === "string") drafts[id][lang][field.name] = value.slice(0, field.maxLength);
    }
  }
}

try {
  const saved = JSON.parse(localStorage.getItem(storageKey));
  if (saved?.drafts) {
    for (const id of Object.keys(examples)) restoreDraft(id, saved.drafts[id]);
    if (Object.hasOwn(examples, saved.selected)) selected = saved.selected;
    language = saved.language === "en" ? "en" : "zh";
    note.textContent = "已恢复本机草稿";
  } else {
    const previous = JSON.parse(localStorage.getItem("dotzuki:moonvale:draft:1"));
    if (previous) {
      restoreDraft(selected, previous);
      language = previous.language === "en" ? "en" : "zh";
      note.textContent = "已恢复本机草稿";
    }
  }
} catch { /* The editor also works without persistent storage. */ }

function saveDraft() {
  try {
    localStorage.setItem(storageKey, JSON.stringify({ drafts, selected, language }));
    note.textContent = "草稿已存到本机";
  } catch {
    note.textContent = "草稿保留在当前页面";
  }
}

function updateEditor() {
  for (const field of fields) {
    field.value = drafts[selected][language][field.name];
    field.lang = language;
    field.setCustomValidity("");
  }
  for (const button of languageButtons) {
    button.setAttribute("aria-pressed", String(button.dataset.lang === language));
  }
  for (const button of exampleOptions.children) {
    button.setAttribute("aria-pressed", String(button.dataset.example === selected));
  }
  examplePrompt.textContent = examples[selected].prompt;
  error.hidden = true;
  updateSource();
}

function updateSource() {
  source.textContent = sceneSource(drafts[selected]);
  if (runner && !run.disabled) {
    status.textContent = lastRun === language + source.textContent ? "试玩中" : "有修改待试玩";
  }
}

form.addEventListener("input", (event) => {
  const field = event.target;
  if (!fields.includes(field)) return;
  field.setCustomValidity("");
  drafts[selected][language][field.name] = field.value;
  error.hidden = true;
  saveDraft();
  updateSource();
});
for (const [id, example] of Object.entries(examples)) {
  const button = document.createElement("button");
  button.type = "button";
  button.dataset.example = id;
  button.textContent = example.title;
  button.addEventListener("click", () => {
    selected = id;
    updateEditor();
    saveDraft();
  });
  exampleOptions.append(button);
}
for (const button of languageButtons) {
  button.addEventListener("click", () => {
    language = button.dataset.lang;
    updateEditor();
    saveDraft();
  });
}

function actionButton(label, activate) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  button.addEventListener("click", activate);
  actions.append(button);
  return button;
}

function pulse(bit) {
  runner.advance(0);
  runner.advance(bit);
  runner.advance(0);
}

function showPrompt() {
  const serialized = runner.story_prompt();
  if (serialized === lastPrompt) return;
  const previous = lastPrompt && JSON.parse(lastPrompt);
  lastPrompt = serialized;
  const prompt = serialized && JSON.parse(serialized);
  // A keyboard cursor move keeps the real choice buttons and their focus intact.
  if (prompt?.choices && previous?.choices && JSON.stringify(prompt.choices) === JSON.stringify(previous.choices)) {
    [...actions.children].forEach((button, index) => {
      button.setAttribute("aria-current", String(index === prompt.selected));
    });
    return;
  }
  const hadFocus = actions.contains(document.activeElement);
  actions.replaceChildren();
  if (prompt?.text !== undefined) {
    line.textContent = prompt.text;
    line.lang = canvas.lang;
    actionButton("继续对白", () => {
      pulse(1);
      paint();
    });
  } else if (prompt?.choices) {
    line.lang = "zh";
    line.textContent = "你想怎么回答？";
    prompt.choices.forEach((choice, index) => {
      const button = actionButton(choice, () => {
        const current = JSON.parse(runner.story_prompt());
        const steps = (index - current.selected + current.choices.length) % current.choices.length;
        for (let step = 0; step < steps; step++) pulse(128);
        pulse(1);
        paint();
      });
      button.lang = canvas.lang;
      button.setAttribute("aria-current", String(index === prompt.selected));
    });
  } else {
    line.lang = "zh";
    line.textContent = "这段剧情结束了。点地图可以走动，也可以回去改写另一个结局。";
    actionButton("继续编辑", () => {
      fields[0].focus();
      fields[0].select();
    });
    actionButton("再玩一次", () => form.requestSubmit());
  }
  if (hadFocus) actions.firstElementChild?.focus({ preventScroll: true });
}

function paint(force = false) {
  if (runner.present(context, force) || force) showPrompt();
}

function heldInput() {
  let input = 0;
  for (const code of held) input |= directions[code];
  return input;
}

function nextFrame() {
  frame = 0;
  runner.advance(heldInput());
  paint();
  schedule();
}

function schedule() {
  if (runner && !frame && onScreen && !document.hidden) frame = requestAnimationFrame(nextFrame);
}

function pause() {
  cancelAnimationFrame(frame);
  frame = 0;
  held.clear();
  runner?.cancel_navigation();
}
if ("IntersectionObserver" in window) {
  new IntersectionObserver(([entry]) => {
    onScreen = entry.isIntersecting;
    if (onScreen) schedule();
    else pause();
  }).observe(preview);
}
document.addEventListener("visibilitychange", () => {
  if (document.hidden) pause();
  else schedule();
});
window.addEventListener("pagehide", pause);
window.addEventListener("pageshow", schedule);
window.addEventListener("blur", () => held.clear());
canvas.addEventListener("blur", () => {
  held.clear();
  runner?.cancel_navigation();
});
canvas.addEventListener("contextrestored", () => { if (runner) paint(true); });

const directions = { ArrowRight: 16, ArrowLeft: 32, ArrowUp: 64, ArrowDown: 128, KeyD: 16, KeyA: 32, KeyW: 64, KeyS: 128 };
canvas.addEventListener("keydown", (event) => {
  const bit = directions[event.code];
  const confirm = ["Enter", "Space", "KeyZ"].includes(event.code);
  if (!bit && !confirm) return;
  event.preventDefault();
  if (event.repeat) return;
  if (confirm) pulse(1);
  else {
    held.add(event.code);
    runner.advance(heldInput());
  }
  paint();
});
canvas.addEventListener("keyup", (event) => {
  if (held.delete(event.code)) {
    event.preventDefault();
    runner.advance(heldInput());
    paint();
  }
});
let tap;
canvas.addEventListener("pointerdown", (event) => {
  tap = event.isPrimary && event.button === 0 ? { x: event.clientX, y: event.clientY, id: event.pointerId } : null;
});
canvas.addEventListener("pointercancel", () => { tap = null; });
canvas.addEventListener("pointerup", (event) => {
  const start = tap;
  tap = null;
  if (!start || start.id !== event.pointerId || Math.hypot(event.clientX - start.x, event.clientY - start.y) > 8) return;
  const rect = canvas.getBoundingClientRect();
  runner.click_to_move((event.clientX - rect.left) * canvas.width / rect.width,
    (event.clientY - rect.top) * canvas.height / rect.height);
});

function validDraft() {
  for (const lang of [language, language === "en" ? "zh" : "en"]) {
    const field = fields.find(input => !drafts[selected][lang][input.name].trim());
    if (field) {
      language = lang;
      updateEditor();
      field.setCustomValidity("请补全这段文字。");
      field.reportValidity();
      return false;
    }
  }
  return true;
}

download.addEventListener("click", () => {
  if (!validDraft()) return;
  const file = new Blob([sceneSource(drafts[selected])], { type: "text/plain;charset=utf-8" });
  const url = URL.createObjectURL(file);
  const link = document.createElement("a");
  link.href = url;
  link.download = "moonvale-" + selected + ".scene";
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
});

form.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (run.disabled || !validDraft()) return;
  const script = sceneSource(drafts[selected]);
  const lang = language;
  run.disabled = true;
  runLabel.textContent = "载入中…";
  status.textContent = runner ? "载入新剧情…" : "正在载入引擎…";
  error.hidden = true;
  try {
    context ??= canvas.getContext("2d");
    if (!context) throw new Error("浏览器无法创建游戏画面。");
    const fresh = await playScene(script, lang);
    pause();
    runner?.free();
    runner = fresh;
    lastRun = lang + script;
    lastPrompt = null;
    canvas.lang = lang;
    canvas.hidden = false;
    poster.hidden = true;
    hint.hidden = false;
    status.dataset.playing = "";
    runner.advance(0);
    paint(true);
    schedule();
    canvas.focus({ preventScroll: true });
    if (matchMedia("(max-width: 720px)").matches) preview.scrollIntoView({ block: "start" });
  } catch (reason) {
    error.textContent = "未能开始本次试玩。请重试。" + (reason?.message || String(reason));
    error.hidden = false;
    status.textContent = runner ? "上次试玩中" : "未启动";
  } finally {
    run.disabled = false;
    runLabel.textContent = runner ? "重新运行试玩" : "运行试玩";
    if (error.hidden) updateSource();
  }
});

updateEditor();
document.getElementById("example-picker").hidden = false;
run.disabled = false;
download.disabled = false;
