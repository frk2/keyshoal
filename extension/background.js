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
