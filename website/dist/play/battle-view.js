const commands = { Fight: "战斗", Party: "队伍", Run: "撤退", Item: "道具" };
const lines = {
  "You won the battle!": "你赢得了切磋！", "You lost the battle…": "这场切磋结束了。",
  "Critical hit!": "击中要害！", "But it missed!": "这次没有命中。", "Got away safely!": "顺利撤退了。",
  "But there wasn't enough MP!": "魔力不足。", "It's super effective!": "效果拔群！",
};
export function battleLabel(text, lang) {
  if (!text || lang === "en") return text;
  return commands[text] ?? lines[text] ?? text
    .replace(/^(.+) used (.+)!$/, "$1使出了「$2」！")
    .replace(/^(\d+) damage!$/, "造成 $1 点伤害！")
    .replace(/^(.+) fainted!$/, "$1累得趴下了。")
    .replace(/^Go, (.+)!$/, "上吧，$1！");
}

export function battleView(canvas) {
  const ctx = canvas.getContext("2d");
  const images = new Map();
  let scene;
  function sprite(path) {
    if (!images.has(path)) {
      const img = new Image();
      images.set(path, img);
      img.onload = draw;
      img.src = new URL("./moonvale/" + path + ".png", import.meta.url);
    }
    const img = images.get(path);
    return img.complete && img.naturalWidth ? img : null;
  }
  function draw() {
    if (!scene || !ctx) return;
    const { battle, avatar, lang } = scene;
    const c = ctx;
    c.imageSmoothingEnabled = false;
    const atlas = sprite("tileset");
    function tile(gid, x, y, size = 16) {
      if (atlas) c.drawImage(atlas, (gid - 1) % 16 * 16, Math.floor((gid - 1) / 16) * 16, 16, 16, x, y, size, size);
    }
    const rect = (x, y, w, h, color) => { c.fillStyle = color; c.fillRect(x, y, w, h); };
    const text = (value, x, y, size, color) => {
      c.fillStyle = color;
      c.font = size + 'px "Noto Sans CJK SC", system-ui, sans-serif';
      c.fillText(value, x, y);
    };
    rect(0, 0, 320, 240, "#b2be48");
    for (let x = 0; x < 20; x++) for (let y = 0; y < 11; y++) {
      tile((x * 7 + y * 23) % 11 === 0 ? 104 : 1, x * 16, y * 16);
    }
    for (const [x, y, gid] of [[0, 0, 75], [16, 0, 76], [32, 0, 77], [0, 16, 91], [16, 16, 92], [32, 16, 93],
      [277, 0, 72], [293, 0, 73], [309, 0, 74], [277, 16, 88], [293, 16, 89], [309, 16, 90],
      [15, 103, 102], [35, 101, 103], [288, 127, 103], [300, 128, 102], [188, 87, 104]]) tile(gid, x, y);
    function island(x, y, w) {
      rect(x + 6, y - 3, w - 12, 12, "#8c9b3c"); rect(x, y, w, 6, "#8c9b3c");
      rect(x + 7, y - 5, w - 14, 8, "#c8ce68"); rect(x + 2, y - 2, w - 4, 5, "#c8ce68");
    }
    island(177, 82, 102);
    island(16, 151, 110);
    const hero = sprite(avatar);
    if (hero) c.drawImage(hero, 0, 32, 24, 32, 22, 66, 72, 96);
    const foe = sprite("mossling");
    if (foe) c.drawImage(foe, 0, 0, 24, 32, 192, -6, 72, 96);
    function panel(x, y, actor, player) {
      const w = 137;
      rect(x, y + 2, w, 34, "#30312c"); rect(x + 2, y, w - 4, 38, "#30312c");
      rect(x + 2, y + 2, w - 4, 33, "#fcf4da");
      text(actor.name, x + 7, y + 15, 12, "#282730");
      text(actor.hp + "/" + actor.maxHp, x + 82, y + 15, 10, "#343d32");
      rect(x + 8, y + 21, 119, 5, "#b6ab8e");
      rect(x + 8, y + 21, Math.ceil(119 * actor.hp / actor.maxHp), 5, actor.hp > actor.maxHp / 3 ? "#51815c" : "#c56b53");
      if (player) text("MP " + actor.mp, x + 8, y + 34, 8, "#51536a");
    }
    panel(8, 8, battle.enemy, false);
    panel(175, 118, battle.player, true);
    rect(0, 168, 320, 72, "#24222d"); rect(5, 173, 310, 62, "#f4eddc");
    if (battle.choices.length) {
      text(lang === "zh" ? "选择行动" : "Choose an action", 14, 190, 11, "#746273");
      let y = 208;
      battle.choices.forEach((value, i) => {
        const x = i % 2 ? 156 : 14;
        if (i > 0 && i % 2 === 0) y += 18;
        if (i === battle.selected) text("▶", x, y, 10, "#684875");
        text(battleLabel(value, lang), x + 16, y, 12, "#302a33");
      });
    } else {
      const message = battleLabel(battle.text, lang) || "";
      let row = "", y = 196;
      c.font = '13px system-ui, sans-serif';
      for (const ch of message) {
        if (row && c.measureText(row + ch).width > 284) { text(row, 15, y, 13, "#302a33"); row = ""; y += 19; }
        row += ch;
      }
      text(row, 15, y, 13, "#302a33");
    }
  }
  return (battle, avatar, lang) => {
    scene = battle ? { battle, avatar, lang } : null;
    canvas.hidden = !scene;
    if (scene) draw();
  };
}
