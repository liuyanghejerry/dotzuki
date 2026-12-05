import { buildVillage, prepareVillage, sceneSource } from "./project.js?v=7";
import { doors, loadWorld, luna, maps, otherRoom, saveWorld, tracks, trainer } from "./world.js";
import { worldEditor } from "./world-editor.js";
import { gameAudio } from "./audio.js";
import { battleLabel, battleView } from "./battle-view.js?v=5";
import { storyExamples } from "./examples.js";

const form = document.getElementById("story-form");
const fields = [...form.querySelectorAll("input, textarea")];
const languageButtons = document.querySelectorAll("[data-lang]");
const exampleOptions = document.getElementById("story-examples");
const examplePrompt = document.getElementById("example-prompt");
const run = document.getElementById("run-story");
const download = document.getElementById("download-scene");
const openCloud = document.getElementById("open-cloud-editor");
const runLabel = run.querySelector("span");
const note = document.getElementById("draft-note");
const error = document.getElementById("story-error");
const source = document.getElementById("scene-source");
const status = document.getElementById("game-status");
const canvas = document.getElementById("game-screen");
const poster = document.getElementById("game-poster");
const preview = document.getElementById("game-preview");
const loading = document.getElementById("game-loading");
const loadingStage = document.getElementById("loading-stage");
const loadingAmount = document.getElementById("loading-amount");
const loadingMeter = document.getElementById("loading-meter");
const retry = document.getElementById("retry-game");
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
const explore = document.getElementById("explore");
const enterVillage = document.getElementById("enter-village");
const exploreHint = hint.textContent;
const mute = document.getElementById("mute-music");
const worldNote = document.getElementById("world-note");
const locationLabel = document.getElementById("game-location");
const audio = gameAudio();
const drawBattle = battleView(document.getElementById("battle-field"));
const world = loadWorld();
let applied;
let route;
let storyEnded = false;
let lastTime = 0;
let elapsed = 0;
let windowActive = true;
const editor = worldEditor(world, worldChanged);
const workbench = document.querySelector(".workbench");
let resourceProgress = { step: "download" };
let standby;
let preloadStarted = false;

function worldKey(settings) {
  return JSON.stringify([settings.avatar, settings.west, settings.tiles]);
}

function villageKey(draft, lang, settings, startMap) {
  return JSON.stringify([draft, lang, worldKey(settings), startMap]);
}

const stages = {
  download: "正在下载试玩引擎", engine: "正在启动试玩引擎",
  assets: "正在读取村庄素材", build: "正在生成你的村庄",
};
function showProgress({ step, loaded = 0, total = 0 }) {
  const percent = total > 0 && loaded <= total ? Math.floor(100 * loaded / total) : null;
  let amount = "";
  if (percent !== null) amount = percent + "%";
  else if (loaded) amount = loaded < 1_000_000 ? Math.ceil(loaded / 1000) + " KB" : (loaded / 1_000_000).toFixed(1) + " MB";
  if (loadingStage.textContent === stages[step] && loadingAmount.textContent === amount) return;
  if (loadingStage.textContent !== stages[step]) loadingStage.textContent = stages[step];
  loadingAmount.textContent = amount;
  if (percent === null) loadingMeter.removeAttribute("aria-valuenow");
  else {
    loadingMeter.setAttribute("aria-valuenow", String(percent));
    loadingMeter.style.setProperty("--progress", percent + "%");
  }
}
function reportResources(progress) {
  resourceProgress = progress;
  if (!loading.hidden) showProgress(progress);
}

async function warmVillage() {
  if (preloadStarted || runner || !loading.hidden || navigator.connection?.saveData) return;
  preloadStarted = true;
  try {
    const resources = await prepareVillage(reportResources);
    await new Promise(resolve => {
      if (window.requestIdleCallback) window.requestIdleCallback(resolve, { timeout: 1000 });
      else setTimeout(resolve, 0);
    });
    if (runner || !loading.hidden || !error.hidden) return;
    const draft = drafts[selected], startMap = editor.startMap();
    standby = {
      key: villageKey(draft, language, world, startMap),
      game: buildVillage(resources, draft, language, world, startMap),
    };
    status.textContent = "村庄已就绪";
  } catch {
    // A user launch retries failed resources and can report the error in context.
  }
}

async function takeVillage(key, draft, lang, settings, startMap) {
  const ready = standby;
  standby = undefined;
  if (ready?.key === key) return ready.game;
  ready?.game.free();
  const resources = await prepareVillage(reportResources);
  showProgress({ step: "build" });
  // Give the browser a paint before synchronous WASM project construction.
  if (!document.hidden) await new Promise(resolve => requestAnimationFrame(() => setTimeout(resolve, 0)));
  return buildVillage(resources, draft, lang, settings, startMap);
}
function syncMusic() {
  audio.clear();
  runner?.set_music(world.muted ? undefined : world.music);
  editor.refreshMusic();
}
function worldChanged(kind) {
  const saved = saveWorld(world);
  if (kind === "music") {
    if (!world.muted && !audio.unlock()) {
      world.muted = true;
      saveWorld(world);
      worldNote.textContent = "此浏览器无法播放配乐";
    } else worldNote.textContent = world.muted ? "音乐已静音" : "配乐 · " + tracks[world.music];
    syncMusic();
    if (!runner && !world.muted) startGame({ exploreWorld: true, audition: true });
  } else {
    worldNote.textContent = saved ? "修改已存到本机" : "修改保留在当前页面";
  }
  updateSource();
}
mute.addEventListener("click", () => { world.muted = !world.muted; worldChanged("music"); });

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
    status.textContent = lastRun === language + source.textContent && worldKey(applied) === worldKey(world) ? "试玩中" : "有修改待试玩";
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

function pulse(bit, game = runner) {
  game.advance(0);
  game.advance(bit);
  game.advance(0);
}

// The workshop draft has one opening, two choices and one reply per choice.
// Players can read it immediately, then continue at the same line in the runner.
function showDraftDialogue(lines, lang, dialogue) {
  const hadFocus = actions.contains(document.activeElement);
  function option(label, page, ...inputs) {
    return actionButton(label, () => {
      dialogue.page = page;
      dialogue.inputs.push(...inputs);
      showDraftDialogue(lines, lang, dialogue);
    });
  }
  actions.replaceChildren();
  line.lang = "zh";
  if (dialogue.page === "choices") {
    line.textContent = "你想怎么回答？";
    option(lines.firstChoice, "firstReply", 1).lang = lang;
    option(lines.secondChoice, "secondReply", 128, 1).lang = lang;
  } else if (dialogue.page === "finished") {
    line.textContent = "这段剧情结束了。村庄准备好后就能自由走动。";
  } else {
    line.lang = lang;
    line.textContent = "Luna: " + lines[dialogue.page];
    option("继续对白", dialogue.page === "opening" ? "choices" : "finished", 1);
  }
  if (hadFocus) actions.firstElementChild?.focus({ preventScroll: true });
}

function offerDraftPreview(lines, lang, dialogue, startMap) {
  actions.replaceChildren();
  line.lang = "zh";
  if (dialogue.page) showDraftDialogue(lines, lang, dialogue);
  else if (startMap === "Moonvale") {
    line.textContent = "等村门打开时，可以先和 Luna 聊聊。";
    actionButton("和 Luna 交谈", () => {
      dialogue.page = "opening";
      showDraftDialogue(lines, lang, dialogue);
    });
  } else line.textContent = "正在准备" + maps[startMap].name + "。";
}

function moveTo(tile, title, npc) {
  if (!runner.walk_to_tile(...tile)) return;
  route = { map: runner.map_id(), title, npc };
  if (npc && runner.interact_at(...npc)) route = null;
  paint(true);
}

function showPrompt() {
  const story = runner.story_prompt();
  const battleRaw = runner.battle_prompt();
  const map = runner.map_id();
  if (route && (map !== route.map || story || battleRaw)) route = null;
  const key = JSON.stringify([map, story, battleRaw, route?.title]);
  if (key === lastPrompt?.key) return;
  const previous = lastPrompt;
  const battle = battleRaw && JSON.parse(battleRaw);
  const prompt = battle || (story && JSON.parse(story));
  if (previous?.story && !prompt && !route) storyEnded = true;
  lastPrompt = { key, prompt, story, battle };
  const labels = prompt?.choices;
  drawBattle(battle, applied.avatar, canvas.lang);
  hint.textContent = battle ? "点按钮或用方向键选择行动，回车确认，Esc 返回。" : exploreHint;
  locationLabel.textContent = "月见山谷 · " + (battle ? "苔球切磋" : maps[map]?.name || "村口");
  if (labels?.length && previous?.prompt?.choices?.length && !!previous.battle === !!battle &&
      JSON.stringify(labels) === JSON.stringify(previous.prompt.choices)) {
    [...actions.querySelectorAll("[data-option]")].forEach((button, index) => {
      button.setAttribute("aria-current", String(index === prompt.selected));
    });
    return;
  }
  const hadFocus = actions.contains(document.activeElement);
  actions.replaceChildren();
  line.lang = "zh";
  if (prompt?.text != null) {
    line.textContent = battle ? battleLabel(prompt.text, canvas.lang) : prompt.text;
    line.lang = canvas.lang;
    actionButton(battle ? "继续战斗" : "继续对白", () => { pulse(1); paint(true); });
  } else if (labels?.length) {
    line.textContent = battle ? prompt.player.name + " " + prompt.player.hp + "/" + prompt.player.maxHp +
      " HP · " + prompt.enemy.name + " " + prompt.enemy.hp + "/" + prompt.enemy.maxHp + " HP" : "你想怎么回答？";
    labels.forEach((value, index) => {
      const button = actionButton(battle ? battleLabel(value, canvas.lang) : value, () => {
        const current = JSON.parse(battle ? runner.battle_prompt() : runner.story_prompt());
        const steps = (index - current.selected + current.choices.length) % current.choices.length;
        for (let step = 0; step < steps; step++) pulse(128);
        pulse(1);
        paint(true);
      });
      if (battle && value.startsWith("× ")) button.disabled = true;
      button.dataset.option = index;
      button.lang = canvas.lang;
      button.setAttribute("aria-current", String(index === prompt.selected));
    });
    if (battle && !labels.includes("Fight")) actionButton("返回", () => { pulse(2); paint(true); });
  } else if (route) {
    line.textContent = route.title + "…";
    actionButton("停下", () => { route = null; runner.cancel_navigation(); paint(true); });
  } else if (map === "Moonvale") {
    line.textContent = storyEnded ? "这段剧情结束了。点地面继续走，也可以去村里切磋。" : "点地面自由走动，或选一个目的地。";
    actionButton("去西门 · " + maps[applied.west].name, () => moveTo(doors.west, "正在走向西门"));
    actionButton("去东门 · " + maps[otherRoom(applied.west)].name, () => moveTo(doors.east, "正在走向东门"));
    actionButton("找苔球切磋", () => moveTo([trainer[0], trainer[1] + 1], "正在前往切磋", trainer));
    actionButton("和 Luna 交谈", () => moveTo([luna[0], luna[1] + 1], "正在走向 Luna", luna));
    if (storyEnded) {
      actionButton("带进云编辑器继续写", openInCloudEditor);
      actionButton("继续编辑", () => { editor.tab("story"); fields[0].focus(); fields[0].select(); });
      actionButton("再玩一次", () => form.requestSubmit());
    }
  } else {
    line.textContent = "走到门口可以回村。这里的地板也能在「地图与房门」里修改。";
    actionButton("出门回村", () => moveTo([10, 12], "正在走向出口"));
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

const frameMs = 1000 / 59.7275;
function nextFrame(time) {
  frame = 0;
  elapsed += lastTime ? Math.min(time - lastTime, 5 * frameMs) : frameMs;
  lastTime = time;
  while (elapsed >= frameMs) {
    elapsed -= frameMs;
    runner.advance(heldInput());
    if (route?.npc && runner.map_id() === route.map && runner.interact_at(...route.npc)) route = null;
  }
  paint();
  if (!world.muted) audio.feed(runner.take_audio());
  schedule();
}
function schedule() {
  if (runner && loading.hidden && !frame && onScreen && windowActive && !document.hidden) frame = requestAnimationFrame(nextFrame);
}
function pause() {
  cancelAnimationFrame(frame);
  frame = lastTime = elapsed = 0;
  held.clear();
  audio.clear();
}
if ("IntersectionObserver" in window) {
  new IntersectionObserver(([entry]) => {
    onScreen = entry.isIntersecting;
    if (onScreen) schedule();
    else pause();
  }).observe(workbench);
}
document.addEventListener("visibilitychange", () => { if (document.hidden) pause(); else schedule(); });
window.addEventListener("pagehide", pause);
window.addEventListener("pageshow", schedule);
window.addEventListener("blur", () => { windowActive = false; pause(); });
window.addEventListener("focus", () => { windowActive = true; schedule(); });
canvas.addEventListener("blur", () => {
  held.clear();
  if (!route) runner?.cancel_navigation();
});
canvas.addEventListener("contextrestored", () => { if (runner) paint(true); });

const directions = { ArrowRight: 16, ArrowLeft: 32, ArrowUp: 64, ArrowDown: 128, KeyD: 16, KeyA: 32, KeyW: 64, KeyS: 128 };
canvas.addEventListener("keydown", (event) => {
  const bit = directions[event.code];
  const confirm = ["Enter", "Space", "KeyZ"].includes(event.code);
  const back = ["Escape", "KeyX", "Backspace"].includes(event.code);
  if (!runner || (!bit && !confirm && !back)) return;
  event.preventDefault();
  if (event.repeat) return;
  if (route) {
    route = null;
    runner.cancel_navigation();
    showPrompt();
  }
  if (confirm || back) pulse(confirm ? 1 : 2);
  else if (lastPrompt?.battle?.choices.length && (bit === 16 || bit === 32)) {
    // The guest battle menu also lays commands side by side.
    pulse(bit === 16 ? 128 : 64);
  } else {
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
  const x = (event.clientX - rect.left) * canvas.width / rect.width;
  const y = (event.clientY - rect.top) * canvas.height / rect.height;
  const npc = runner.npc_at_pixel(x, y);
  if (npc) {
    moveTo([npc[0], npc[1] + 1], npc[0] === luna[0] ? "正在走向 Luna" : "正在前往切磋", npc);
  } else if (runner.click_to_move(x, y)) {
    route = null;
    showPrompt();
  }
});

function validDraft() {
  for (const lang of [language, language === "en" ? "zh" : "en"]) {
    const field = fields.find(input => !drafts[selected][lang][input.name].trim());
    if (field) {
      language = lang;
      updateEditor();
      field.setCustomValidity("请补全这段文字。");
      editor.tab("story");
      field.reportValidity();
      return false;
    }
  }
  return true;
}

function encodeBase64UrlUtf8(text) {
  const bytes = new TextEncoder().encode(text);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function openInCloudEditor() {
  if (!validDraft()) return;
  const origin = window.__dotzukiCloudOrigin || "https://app.dotzuki.com";
  const payload = {
    v: 1,
    title: examples[selected]?.title || "岔路",
    lang: language,
    scene: sceneSource(drafts[selected]),
    west: world.west,
    tiles: world.tiles.Moonvale,
  };
  location.href = origin + "/import/moonvale#" + encodeBase64UrlUtf8(JSON.stringify(payload));
}

openCloud?.addEventListener("click", openInCloudEditor);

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

form.addEventListener("submit", event => { event.preventDefault(); startGame({ exploreWorld: false }); });
explore.addEventListener("click", () => startGame({ exploreWorld: true }));

enterVillage.addEventListener("click", () => startGame({ exploreWorld: true, startMap: "Moonvale" }));

async function startGame({ exploreWorld, audition = false, startMap = exploreWorld ? editor.startMap() : "Moonvale" }, retryState) {
  if (run.disabled || (!exploreWorld && !validDraft())) return;
  const draft = structuredClone(drafts[selected]);
  if (exploreWorld) {
    for (const lang of ["zh", "en"]) {
      for (const field of fields) {
        if (!draft[lang][field.name].trim()) draft[lang][field.name] = examples[selected][lang][field.name];
      }
    }
  }
  const lang = language;
  const settings = structuredClone(world);
  const key = villageKey(draft, lang, settings, startMap);
  const dialogue = retryState?.key === key ? retryState.dialogue : { page: exploreWorld ? null : "opening", inputs: [] };
  const focusAtLaunch = document.activeElement;
  if (!world.muted) audio.unlock();
  pause();
  run.disabled = explore.disabled = enterVillage.disabled = true;
  enterVillage.hidden = true;
  canvas.inert = true;
  actions.inert = Boolean(runner);
  runLabel.textContent = "准备试玩…";
  status.textContent = "准备试玩";
  delete status.dataset.playing;
  error.hidden = true;
  loading.hidden = false;
  showProgress(resourceProgress);
  if (!audition && matchMedia("(max-width: 720px)").matches) preview.scrollIntoView({ block: "start" });
  let fresh;
  try {
    if (!runner && standby?.key !== key) offerDraftPreview(draft[lang], lang, dialogue, startMap);
    context ??= canvas.getContext("2d");
    if (!context) throw new Error("浏览器无法创建游戏画面。");
    fresh = await takeVillage(key, draft, lang, settings, startMap);
    if (dialogue.page) fresh.interact_at(...luna);
    fresh.advance(0);
    for (const input of dialogue.inputs) pulse(input, fresh);
    runner?.free();
    runner = fresh;
    fresh = undefined;
    applied = settings;
    lastRun = lang + sceneSource(draft);
    lastPrompt = route = null;
    storyEnded = dialogue.page === "finished";
    canvas.lang = lang;
    canvas.hidden = hint.hidden = mute.hidden = false;
    poster.hidden = true;
    syncMusic();
    paint(true);
  } catch (reason) {
    fresh?.free();
    error.querySelector("span").textContent = "未能开始本次试玩。" + (reason?.message || String(reason));
    retry.onclick = () => startGame({ exploreWorld, audition, startMap }, { key, dialogue });
    error.hidden = false;
    status.textContent = runner ? "上次试玩中" : "载入失败";
  } finally {
    loading.hidden = true;
    enterVillage.hidden = false;
    canvas.inert = actions.inert = false;
    run.disabled = explore.disabled = enterVillage.disabled = false;
    runLabel.textContent = runner ? "重新运行剧情" : "运行剧情";
    if (runner) status.dataset.playing = "";
    if (error.hidden) updateSource();
    if (!audition && error.hidden && (document.activeElement === document.body || document.activeElement === focusAtLaunch)) {
      canvas.focus({ preventScroll: true });
    }
    schedule();
  }
}

updateEditor();
document.getElementById("example-picker").hidden = false;
run.disabled = explore.disabled = enterVillage.disabled = download.disabled = false;
if (openCloud) openCloud.disabled = false;
if ("IntersectionObserver" in window) {
  const nearby = new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting) return;
    nearby.disconnect();
    warmVillage();
  }, { rootMargin: "480px 0px" });
  nearby.observe(workbench);
}
workbench.addEventListener("focusin", warmVillage, { once: true });
for (const link of document.querySelectorAll('a[href="#playground"]')) {
  for (const event of ["pointerenter", "focus", "click"]) link.addEventListener(event, warmVillage, { once: true });
}
