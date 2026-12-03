import { avatars, brushes, loadMaps, maps, otherRoom, tracks } from "./world.js";

const byId = id => document.getElementById(id);
function choice(group, value, label, activate) {
  const button = document.createElement("button");
  button.type = "button";
  button.dataset.value = value;
  button.textContent = label;
  button.addEventListener("click", activate);
  group.append(button);
  return button;
}
function mark(group, value) {
  for (const button of group.children) button.setAttribute("aria-pressed", String(button.dataset.value === String(value)));
}

export function worldEditor(world, change) {
  const avatarGroup = byId("avatars");
  const musicGroup = byId("music-tracks");
  const mapGroup = byId("map-locations");
  const palette = byId("tile-brushes");
  const canvas = byId("tile-editor");
  const ctx = canvas.getContext("2d");
  const undo = byId("undo-paint");
  const door = byId("west-room");
  const tabs = [...document.querySelectorAll(".workshop-tabs button")];
  const atlas = new Image();
  let activeTab = "story";
  let mapId = "Moonvale";
  let brush = 1;
  let baseMaps;
  let stroke;
  let focus = [0, 0];
  const history = { Moonvale: [], Cottage: [], Shop: [] };
  const cell = 32; // 2× logical pixels leaves room for a crisp one-pixel editor grid.
  const columns = 16, rows = 8;
  canvas.width = columns * cell;
  canvas.height = rows * cell;
  atlas.src = new URL("./moonvale/tileset.png", import.meta.url);

  function tab(name) {
    activeTab = name;
    tabs.forEach(button => {
      const active = button.id === "tab-" + name;
      button.setAttribute("aria-selected", String(active));
      button.tabIndex = active ? 0 : -1;
      byId(button.getAttribute("aria-controls")).hidden = !active;
    });
    byId("run-story").hidden = name !== "story";
    byId("explore").className = "button " + (name === "story" ? "secondary" : "primary");
    byId("explore").textContent = name === "story" ? "直接探索" : "应用并探索";
    if (name === "map") load();
  }
  tabs.forEach((button, index) => {
    button.addEventListener("click", () => tab(button.id.slice(4)));
    button.addEventListener("keydown", event => {
      const pos = { ArrowRight: (index + 1) % tabs.length, ArrowLeft: (index + tabs.length - 1) % tabs.length, Home: 0, End: tabs.length - 1 }[event.key];
      if (pos === undefined) return;
      event.preventDefault();
      tabs[pos].click();
      tabs[pos].focus();
    });
  });
  for (const [id, avatar] of Object.entries(avatars)) {
    const button = choice(avatarGroup, id, avatar.name, () => {
      world.avatar = id;
      mark(avatarGroup, id);
      change("world");
    });
    const sprite = document.createElement("span");
    sprite.className = "avatar-sprite";
    sprite.style.backgroundImage = 'url("./play/moonvale/' + id + '.png")';
    button.prepend(sprite);
  }
  mark(avatarGroup, world.avatar);
  for (const [id, title] of Object.entries(tracks)) {
    const button = choice(musicGroup, id, title, () => {
      world.music = id;
      world.muted = false;
      refreshMusic();
      change("music");
    });
    const state = document.createElement("small");
    state.setAttribute("aria-hidden", "true");
    button.append(state);
  }
  function refreshMusic() {
    mark(musicGroup, world.music);
    for (const button of musicGroup.children) {
      button.lastElementChild.textContent = button.dataset.value === world.music && !world.muted ? "已开启" : "试听";
    }
    const mute = byId("mute-music");
    mute.textContent = world.muted ? "开启音乐" : "静音";
    mute.setAttribute("aria-pressed", String(!world.muted));
    mute.setAttribute("aria-label", world.muted ? "开启背景音乐" : "静音背景音乐");
  }
  refreshMusic();
  door.value = world.west;
  function showEast() { byId("east-room").textContent = "东门通往" + maps[otherRoom(world.west)].name; }
  showEast();
  door.addEventListener("change", () => {
    world.west = door.value;
    showEast();
    change("world");
  });

  function origin() {
    const [x, y, w, h] = maps[mapId].patch;
    return [x - Math.floor((columns - w) / 2), y - Math.floor((rows - h) / 2) - 1];
  }
  function draw() {
    if (!baseMaps || !atlas.complete || !atlas.naturalWidth || !ctx) return;
    const map = baseMaps[mapId];
    const [ox, oy] = origin();
    const [left, top, width, height] = maps[mapId].patch;
    ctx.imageSmoothingEnabled = false;
    ctx.fillStyle = "#191722";
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    for (const layer of map.layers) {
      if (layer.name === "collision" || layer.visible === false) continue;
      for (let r = 0; r < rows; r++) for (let c = 0; c < columns; c++) {
        const x = ox + c, y = oy + r;
        if (x < 0 || y < 0 || x >= map.width || y >= map.height) continue;
        const gid = (layer.name === "ground" ? world.tiles[mapId][[x, y]] : undefined) ?? layer.data[y * map.width + x];
        if (gid) ctx.drawImage(atlas, (gid - 1) % 16 * 16, Math.floor((gid - 1) / 16) * 16, 16, 16, c * cell, r * cell, cell, cell);
      }
    }
    const boxX = (left - ox) * cell, boxY = (top - oy) * cell;
    ctx.fillStyle = "#18121b85";
    ctx.beginPath();
    ctx.rect(0, 0, canvas.width, canvas.height);
    ctx.rect(boxX, boxY, width * cell, height * cell);
    ctx.fill("evenodd");
    ctx.strokeStyle = "#fff4d23d";
    for (let c = 0; c < width; c++) for (let r = 0; r < height; r++) {
      ctx.strokeRect(boxX + c * cell + .5, boxY + r * cell + .5, cell, cell);
    }
    ctx.lineWidth = 2;
    ctx.strokeStyle = "#ffe6b7";
    ctx.strokeRect(boxX, boxY, width * cell, height * cell);
    if (document.activeElement === canvas) {
      ctx.strokeStyle = "#292237";
      ctx.strokeRect(boxX + focus[0] * cell + 2, boxY + focus[1] * cell + 2, cell - 4, cell - 4);
      ctx.strokeStyle = "#fff8de";
      ctx.strokeRect(boxX + focus[0] * cell + 4, boxY + focus[1] * cell + 4, cell - 8, cell - 8);
    }
    ctx.lineWidth = 1;
  }
  async function load() {
    try {
      [baseMaps] = await Promise.all([loadMaps(), atlas.decode()]);
      draw();
    } catch {
      byId("paint-guide").textContent = "地图预览载入失败。切换工具后可重试。";
    }
  }
  function chooseMap(id) {
    finishStroke();
    mapId = id;
    brush = maps[id].brushes[0];
    focus = [0, 0];
    mark(mapGroup, id);
    palette.replaceChildren();
    for (const gid of maps[id].brushes) {
      const button = choice(palette, gid, brushes[gid], () => { brush = gid; mark(palette, gid); });
      const tile = document.createElement("span");
      tile.className = "tile-chip";
      tile.style.backgroundPosition = '-' + ((gid - 1) % 16 * 16) + 'px -' + (Math.floor((gid - 1) / 16) * 16) + 'px';
      button.prepend(tile);
    }
    mark(palette, brush);
    undo.disabled = !history[id].length;
    draw();
  }
  for (const [id, info] of Object.entries(maps)) choice(mapGroup, id, info.name, () => chooseMap(id));
  chooseMap("Moonvale");
  function paint(x, y) {
    const [left, top, width, height] = maps[mapId].patch;
    if (!baseMaps || x < left || x >= left + width || y < top || y >= top + height) return;
    focus = [x - left, y - top];
    const key = [x, y].join(",");
    const patches = world.tiles[mapId];
    const map = baseMaps[mapId];
    const base = map.layers.find(layer => layer.name === "ground").data[y * map.width + x];
    if ((patches[key] ?? base) !== brush) {
      if (!stroke.has(key)) stroke.set(key, patches[key]);
      if (brush === base) delete patches[key];
      else patches[key] = brush;
    }
    draw();
  }
  function paintPointer(event) {
    const rect = canvas.getBoundingClientRect();
    const [ox, oy] = origin();
    paint(ox + Math.floor((event.clientX - rect.left) / rect.width * columns),
      oy + Math.floor((event.clientY - rect.top) / rect.height * rows));
  }
  function finishStroke() {
    if (stroke?.size) {
      const stack = history[mapId];
      stack.push(stroke);
      if (stack.length > 50) stack.shift();
      undo.disabled = false;
      change("world");
    }
    stroke = null;
  }
  canvas.addEventListener("pointerdown", event => {
    if (!event.isPrimary || event.button !== 0) return;
    stroke = new Map();
    canvas.setPointerCapture(event.pointerId);
    paintPointer(event);
  });
  canvas.addEventListener("pointermove", event => { if (stroke && event.isPrimary && canvas.hasPointerCapture(event.pointerId)) paintPointer(event); });
  canvas.addEventListener("lostpointercapture", finishStroke);
  canvas.addEventListener("focus", draw);
  canvas.addEventListener("blur", draw);
  canvas.addEventListener("keydown", event => {
    const [left, top, width, height] = maps[mapId].patch;
    const delta = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
    if (delta) {
      focus = [Math.max(0, Math.min(width - 1, focus[0] + delta[0])), Math.max(0, Math.min(height - 1, focus[1] + delta[1]))];
      draw();
    } else if (event.key === " " || event.key === "Enter") {
      stroke = new Map();
      paint(left + focus[0], top + focus[1]);
      finishStroke();
    } else return;
    event.preventDefault();
  });
  undo.addEventListener("click", () => {
    for (const [key, value] of history[mapId].pop()) {
      if (value === undefined) delete world.tiles[mapId][key];
      else world.tiles[mapId][key] = value;
    }
    undo.disabled = !history[mapId].length;
    draw();
    change("world");
  });
  return { tab, refreshMusic, startMap: () => activeTab === "map" ? mapId : "Moonvale" };
}
