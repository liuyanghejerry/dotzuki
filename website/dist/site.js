document.documentElement.classList.add("has-js");

function resolveCloudOrigin() {
  const meta = document.querySelector('meta[name="dotzuki-cloud-origin"]')?.content?.trim();
  if (meta) return meta.replace(/\/+$/, "");
  const host = location.hostname;
  if (host === "localhost" || host === "127.0.0.1" || host.endsWith(".localhost")) {
    return "http://app.localhost:5173";
  }
  return "https://app.dotzuki.com";
}

const cloudOrigin = resolveCloudOrigin();
window.__dotzukiCloudOrigin = cloudOrigin;
for (const link of document.querySelectorAll("a[data-cloud-path]")) {
  link.href = cloudOrigin + link.dataset.cloudPath;
}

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
