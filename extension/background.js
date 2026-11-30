// The toolbar badge: how many logins the vault has for the active tab's
// exact HTTPS origin. It asks the desktop app ("known"), which answers with a
// count only, when a tab finishes loading or becomes active. Nothing is kept.
import { native } from './native.js';

chrome.action.setBadgeBackgroundColor({ color: '#16624f' });

async function update(tabId) {
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  if (!tab?.active || !tab.url) return;
  let text = '';
  let title = 'Keyshoal';
  let origin = null;
  try { const url = new URL(tab.url); if (url.protocol === 'https:') origin = url.origin; } catch { /* not a web page */ }
  if (origin) {
    try {
      const { count } = await native({ action: 'known', origin });
      if (count > 0) {
        text = String(count);
        title = count === 1 ? 'Keyshoal has a login for this website' : `Keyshoal has ${count} logins for this website`;
      }
    } catch { title = 'Keyshoal: open and unlock the desktop app'; }
  }
  // The tab may have moved on meanwhile; its next event updates it.
  const now = await chrome.tabs.get(tabId).catch(() => null);
  if (!now || now.url !== tab.url) return;
  await chrome.action.setBadgeText({ tabId, text });
  await chrome.action.setTitle({ tabId, title });
}

chrome.tabs.onUpdated.addListener((tabId, change) => { if (change.status === 'complete') update(tabId); });
chrome.tabs.onActivated.addListener(({ tabId }) => update(tabId));
// The popup asks after it adds a login. Only this extension's own pages may.
chrome.runtime.onMessage.addListener((message, sender) => {
  if (sender.id === chrome.runtime.id && !sender.tab && Number.isInteger(message?.refreshBadge)) update(message.refreshBadge);
});

// The in-page menu (inline.js, menu.html). A user's click on the icon in a
// sign-up form's password field asks for a menu: the worker records one job
// for that tab's top document, in session storage (memory only). The menu
// frame that loads next in that tab claims the job; only it can use the
// job, once, and only within two minutes. On the menu's click the worker
// checks that the same document still shows a sign-up form, has the desktop
// app generate and save the login, and only then fills the form. It never
// submits.
const MENU = chrome.runtime.getURL('menu.html');
const JOB_MS = 120_000;
const jobKey = tabId => 'menu:' + tabId;
async function job(tabId) {
  const key = jobKey(tabId);
  const found = (await chrome.storage.session.get(key))[key];
  return found && Date.now() - found.at < JOB_MS ? found : null;
}
const fromMenu = sender => sender.id === chrome.runtime.id && sender.url?.split(/[?#]/)[0] === MENU &&
  Number.isInteger(sender.tab?.id) && sender.frameId !== 0 && !!sender.documentId;
const fromPage = sender => {
  if (sender.id !== chrome.runtime.id || sender.frameId !== 0 || !Number.isInteger(sender.tab?.id) || !sender.documentId) return false;
  try { const url = new URL(sender.url); return url.protocol === 'https:' && url.origin === sender.origin; } catch { return false; }
};
async function run(target, func, args) {
  const [result] = await chrome.scripting.executeScript({ target, args, func });
  return result?.result;
}

async function inline(message, sender) {
  if (message.inline === 'open' && fromPage(sender)) {
    const username = typeof message.username === 'string' ? message.username.slice(0, 512) : '';
    await chrome.storage.session.set({ [jobKey(sender.tab.id)]: {
      origin: sender.origin, documentId: sender.documentId, username, at: Date.now(), menu: null
    } });
    return { url: MENU };
  }
  if (!fromMenu(sender)) return { error: 'Keyshoal rejected the request.' };
  const tabId = sender.tab.id;
  const expired = { error: 'This Keyshoal menu has expired. Click the Keyshoal icon in the password field again.' };
  if (message.inline === 'close') {
    await chrome.tabs.sendMessage(tabId, { inline: 'close' }, { frameId: 0 }).catch(() => {});
    return {};
  }
  const current = await job(tabId);
  if (!current || (current.menu && current.menu !== sender.documentId)) return expired;
  if (message.inline === 'hello') {
    await chrome.storage.session.set({ [jobKey(tabId)]: { ...current, menu: sender.documentId } });
    return { origin: current.origin, username: current.username, title: new URL(current.origin).hostname.replace(/^www\./, '') };
  }
  if (message.inline !== 'generate' || current.menu !== sender.documentId) return expired;
  await chrome.storage.session.remove(jobKey(tabId));
  const { origin, documentId } = current;
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  let same = false;
  try { same = new URL(tab.url).origin === origin; } catch { /* no tab */ }
  const target = { tabId, documentIds: [documentId] };
  const files = () => chrome.scripting.executeScript({ target, files: ['page.js'] });
  if (!same || !await files().then(() => run(target, origin => !!globalThis.keyshoalPage.signupFields(origin), [origin])).catch(() => false)) {
    return { error: 'The page changed. Nothing was saved.' };
  }
  const title = typeof message.title === 'string' ? message.title : '';
  const username = typeof message.username === 'string' ? message.username : '';
  // The vault saves the login before the page gets the password.
  const saved = await native({ action: 'create', origin, title, username });
  try {
    const filled = await run(target, (origin, login) => globalThis.keyshoalPage.fillSignup(origin, login), [origin, saved]).catch(() => false);
    update(tabId);
    return { title: saved.title, filled: !!filled };
  } finally { saved.password = ''; }
}

chrome.runtime.onMessage.addListener((message, sender, reply) => {
  if (typeof message?.inline !== 'string') return false;
  inline(message, sender).then(reply, error => reply({ error: error.message }));
  return true;
});
