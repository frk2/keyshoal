// The in-page icon. This content script runs in the extension's isolated
// world in the top frame of HTTPS pages; the page cannot read or call it. It
// puts a Keyshoal icon in the password fields of a sign-up form (page.js,
// `signupFields`) and, on the user's own click on that icon, opens the
// Keyshoal menu next to the field. The menu is an extension page in an
// iframe (menu.html): the page can neither read it nor click in it, and the
// menu checks that it is fully visible before it takes a click. The decision
// to generate and save is made there; this script never sees a password and
// sends nothing to the desktop app.
'use strict';

(() => {
  if (window !== window.top || location.protocol !== 'https:' || globalThis.keyshoalInline) return;
  globalThis.keyshoalInline = true;
  const origin = location.origin;
  const SIZE = 20;

  // Everything Keyshoal draws lives in one closed shadow root, on an element
  // outside the page's forms.
  const host = document.createElement('keyshoal-inline');
  host.style.cssText = 'all:initial!important;position:fixed!important;inset:0 auto auto 0!important;' +
    'width:0!important;height:0!important;z-index:2147483647!important;display:block!important';
  const root = host.attachShadow({ mode: 'closed' });
  root.innerHTML = `<style>
    .icon{all:initial;position:fixed;box-sizing:border-box;width:${SIZE}px;height:${SIZE}px;border-radius:5px;background:#16624f;
      color:#fff;font:800 11px/${SIZE}px system-ui,sans-serif;text-align:center;cursor:pointer;box-shadow:0 0 0 1px #fff}
    .icon:hover{background:#0f4a3b}
    .icon:focus-visible{outline:2px solid #16624f;outline-offset:2px}
    iframe{all:initial;position:fixed;width:296px;height:216px;border:1px solid #9ab3a5;border-radius:8px;
      box-shadow:0 6px 24px rgba(0,0,0,.18);background:#f6f5ee;color-scheme:light}
  </style>`;

  let fields = [];      // the sign-up form's password fields
  let icons = [];       // one icon per field
  let menu = null;      // the open menu's iframe
  let tracking = 0;

  function closeMenu() {
    menu?.remove();
    menu = null;
  }

  // Asks the background worker to expect a menu for this document, then
  // opens it below the field. The worker gives the menu its job; the
  // username is only the menu's suggestion, which the user can change.
  async function openMenu(field) {
    closeMenu();
    const found = globalThis.keyshoalPage?.signupFields(origin);
    if (!found?.passwords.includes(field)) return;
    let reply;
    try { reply = await chrome.runtime.sendMessage({ inline: 'open', username: found.username?.value ?? '' }); }
    catch { return; }
    if (!reply?.url) return;
    const rect = field.getBoundingClientRect();
    const frame = document.createElement('iframe');
    frame.src = reply.url;
    frame.title = 'Keyshoal';
    const width = 296, height = 216;
    const left = Math.max(8, Math.min(rect.right - width, innerWidth - width - 8));
    const below = rect.bottom + 6;
    const top = below + height <= innerHeight - 8 ? below : Math.max(8, rect.top - height - 6);
    frame.style.left = left + 'px';
    frame.style.top = top + 'px';
    root.append(frame);
    menu = frame;
  }

  function place() {
    icons.forEach((icon, index) => {
      const rect = fields[index].getBoundingClientRect();
      const shown = rect.width >= 2 * SIZE && rect.height >= SIZE && rect.bottom > 0 && rect.top < innerHeight;
      icon.style.display = shown ? 'block' : 'none';
      icon.style.left = (rect.right - SIZE - 6) + 'px';
      icon.style.top = (rect.top + (rect.height - SIZE) / 2) + 'px';
    });
  }

  // Finds the sign-up form's password fields again and redraws the icons.
  function scan() {
    const found = globalThis.keyshoalPage?.signupFields(origin)?.passwords ?? [];
    if (found.length === fields.length && found.every((field, index) => field === fields[index])) return place();
    for (const icon of icons) icon.remove();
    fields = found;
    icons = fields.map(field => {
      const icon = document.createElement('button');
      icon.className = 'icon';
      icon.type = 'button';
      icon.textContent = 'K';
      icon.title = 'Keyshoal: generate and save a password';
      icon.setAttribute('aria-label', icon.title);
      // Only the user's own click opens the menu: a click the page makes up
      // is not trusted.
      icon.addEventListener('click', event => {
        event.preventDefault();
        event.stopPropagation();
        if (event.isTrusted) openMenu(field);
      });
      icon.addEventListener('mousedown', event => event.preventDefault());
      root.append(icon);
      return icon;
    });
    // The page can move a field without scrolling; follow it while there is one.
    clearInterval(tracking);
    tracking = fields.length ? setInterval(place, 400) : 0;
    if (!fields.length) closeMenu();
    if (fields.length && !host.isConnected) document.documentElement.append(host);
    place();
  }

  let pending = 0;
  const soon = () => { if (!pending) pending = setTimeout(() => { pending = 0; scan(); }, 250); };
  new MutationObserver(soon).observe(document.documentElement, { subtree: true, childList: true, attributes: true,
    attributeFilter: ['type', 'autocomplete', 'hidden', 'style', 'class', 'disabled'] });
  let frame = 0;
  const follow = () => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; place(); }); };
  // The menu never moves under the pointer: scrolling or resizing closes it.
  addEventListener('scroll', () => { closeMenu(); follow(); }, { capture: true, passive: true });
  addEventListener('resize', () => { closeMenu(); follow(); }, { passive: true });
  addEventListener('focusin', soon, true);
  addEventListener('pointerdown', event => { if (menu && event.target !== host) closeMenu(); }, true);
  addEventListener('keydown', event => { if (event.key === 'Escape') closeMenu(); }, true);
  // The background worker closes the menu after it filled the form, or when
  // the menu's Close button is pressed.
  chrome.runtime.onMessage.addListener((message, sender) => {
    if (sender.id === chrome.runtime.id && message?.inline === 'close') closeMenu();
  });
  scan();
})();
