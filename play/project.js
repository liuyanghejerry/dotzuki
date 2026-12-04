import { avatars, loadMaps, paintedMap, roomObjects, tracks } from "./world.js";
const utf8 = new TextEncoder();

function base64(bytes) {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}

function textFile(text) {
  return base64(utf8.encode(text));
}

export function sceneSource(draft, { village = false, encounter = "" } = {}) {
  const opening = village ? "" : '    @trigger(map = "Moonvale", on_enter = true)\n';
  const line = (name) => "@t(" + JSON.stringify(draft.en[name]) + ", " + JSON.stringify(draft.zh[name]) + ")";
  return `game_scene Moonvale {
  @storyline("village_paths") {
${opening}    @speaker("Luna") {
      ${line("opening")}
    }
    @choice {
      @option(${line("firstChoice")}) {
        @speaker("Luna") {
          ${line("firstReply")}
        }
      }
      @option(${line("secondChoice")}) {
        @speaker("Luna") {
          ${line("secondReply")}
        }
      }
    }
  }${encounter ? "\n" + encounter : ""}
}`;
}

async function getAsset(path, onDownload) {
  const response = await fetch(new URL(path, import.meta.url));
  if (!response.ok) throw new Error("无法加载 " + path + "（HTTP " + response.status + "）");
  if (!onDownload || !response.body || typeof TransformStream === "undefined") {
    return new Uint8Array(await response.arrayBuffer());
  }
  // Fetch exposes decoded bytes. An HTTP-compressed response's Content-Length counts different bytes.
  const total = response.headers.has("content-encoding") ? 0 : Number(response.headers.get("content-length"));
  let loaded = 0;
  onDownload(loaded, total);
  const stream = response.body.pipeThrough(new TransformStream({
    transform(chunk, controller) {
      loaded += chunk.byteLength;
      onDownload(loaded, total);
      controller.enqueue(chunk);
    },
  }));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

async function loadEngine(report) {
  report({ step: "download" });
  const [engine, bytes] = await Promise.all([
    import("./engine/dotzuki.js?v=7"),
    getAsset("./engine/dotzuki_bg.wasm.gz?v=7", (loaded, total) => report({ step: "download", loaded, total })),
  ]);
  report({ step: "engine" });
  // Some static hosts already decode the gzip response during transfer.
  let module = bytes;
  if (bytes[0] === 0x1f && bytes[1] === 0x8b) {
    const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
    module = new Response(stream, { headers: { "Content-Type": "application/wasm" } });
  }
  await engine.default({ module_or_path: module });
  report({ step: "assets" });
  return engine.WasmRunner;
}

const decode = bytes => new TextDecoder().decode(bytes);
const jsonFile = obj => textFile(JSON.stringify(obj));
async function loadProject() {
  const entries = [
    ["tileset", "./moonvale/tileset.png"],
    ["luna", "./moonvale/luna.png"], ["mossling", "./moonvale/mossling.png"],
    ...Object.keys(avatars).map(id => [id, "./moonvale/" + id + ".png"]),
    ...Object.keys(tracks).map(id => ["data/audio/music/" + id + ".json", "./music/" + id + ".json"]),
  ];
  const [imagesAndMusic, maps, encounter, script] = await Promise.all([
    Promise.all(entries.map(async ([key, path]) => [key, base64(await getAsset(path))])),
    loadMaps(), getAsset("./battle/encounter.json"), getAsset("./battle/sparring.scene"),
  ]);
  return { assets: Object.fromEntries(imagesAndMusic), maps, battle: JSON.parse(decode(encounter)), encounter: decode(script) };
}

let engineReady, projectReady;
export function prepareVillage(report) {
  engineReady ??= loadEngine(report).catch(error => { engineReady = undefined; throw error; });
  projectReady ??= loadProject().catch(error => { projectReady = undefined; throw error; });
  return Promise.all([engineReady, projectReady]);
}

export function buildVillage([WasmRunner, { assets, maps, battle, encounter }], draft, language, world, startMap) {
  const objects = roomObjects(world);
  const files = {
    ".dotzuki-editor.json": jsonFile({
      name: "Moonvale", dataRoot: "data", gfxRoot: "gfx", game: { entryMap: startMap },
      battle: battle.battle,
      activities: [
        { id: "maps", type: "map", config: { mapsDir: "maps" } },
        { id: "scripts", type: "script", config: { scriptsDir: "maps" } },
        { id: "data", type: "data", config: { tables: battle.tables } },
      ],
    }),
    "gfx/overworld/player/sheet.png": assets[world.avatar],
    "gfx/overworld/npcs/luna.png": assets.luna,
    "gfx/overworld/npcs/mossling.png": assets.mossling,
    "data/maps/Moonvale/script.scene": textFile(sceneSource(draft, { village: true, encounter })),
  };
  for (const [id, map] of Object.entries(maps)) {
    const path = "data/maps/" + id + "/";
    files[path + "tileset.png"] = assets.tileset;
    files[path + "map.tmx.json"] = jsonFile(paintedMap(map, id, world));
    files[path + "objects.json"] = jsonFile(objects[id]);
  }
  for (const [path, record] of Object.entries(battle.records)) {
    const name = record.id === "wayfarer"
      ? avatars[world.avatar][language === "en" ? "en" : "name"] : record.name[language];
    files[path] = jsonFile({ ...record, name });
  }
  for (const id of Object.keys(tracks)) {
    const path = "data/audio/music/" + id + ".json";
    files[path] = assets[path];
  }
  return new WasmRunner(JSON.stringify(files), undefined, language);
}
