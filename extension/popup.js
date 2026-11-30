// The action popup. It is Chrome's own UI, so a page cannot click it: every
// fill, submit and save starts with the user's click here (or Alt+Shift+K to
// open it). The desktop app holds the logins, generates passwords and keeps
// each login's form memory; the popup only relays and draws. It asks for the
// owner's name and email only when the page has a form for them, and fills
// them only on a click here.
import { native } from './native.js';

const status = document.getElementById('status');
const detail = document.getElementById('detail');
const entries = document.getElementById('entries');
const changes = document.getElementById('changes');
const identityBox = document.getElementById('identity');
const add = document.getElementById('add');
function message(text, more = '', done = false) {
  status.textContent = text;
  status.classList.toggle('done', done);
  detail.textContent = more;
}

let tab, origin, documentId;
// The owner's identity from the app ({given, family, email}), or null.
let me = null;
const fullName = () => [me?.given, me?.family].filter(Boolean).join(' ');
const listed = names => names.length < 2 ? names.join('') : names.slice(0, -1).join(', ') + ' and ' + names.at(-1);

// Runs a page.js helper in the original top-frame document of the tab.
async function page(name, ...args) {
  const [current] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (current?.id !== tab.id || new URL(current.url).origin !== origin) throw new Error('The tab changed. Reopen Keyshoal.');
  const target = { tabId: tab.id, documentIds: [documentId] };
  await chrome.scripting.executeScript({ target, files: ['page.js'] });
  const [result] = await chrome.scripting.executeScript({
    target, args: [name, args],
    func: (name, args) => globalThis.keyshoalPage[name](...args)
  });
  return result?.result;
}

const remember = (id, form) => form && native({ action: 'learn', origin, id, form }).catch(() => {});
const busy = on => { for (const button of document.querySelectorAll('button')) button.disabled = on; };

async function signIn(entry, submit) {
  busy(true);
  try {
    const login = await native({ action: 'fill', origin, id: entry.id });
    try {
      let done = await page('fill', origin, login, submit);
      if (!done?.filled) throw new Error('No unambiguous sign-in form was found. Nothing was filled.');
      await remember(entry.id, done.learn);
      if (done.filled === 'identifier') {
        if (!done.submitted) return message('Filled the username. Review the form before continuing.');
        message('Filled the username and continued. Waiting for the password…');
        try { done = await page('continueSignin', origin, login, submit); }
        catch { done = null; }
        if (!done?.filled) return message('Filled the username.', 'On the password page, press Alt+Shift+K again.');
        await remember(entry.id, done.learn);
      }
      entries.replaceChildren();
      if (done.submitted) message(`Signed in with “${entry.title}”.`, 'Keyshoal filled the form and submitted it.', true);
      else message('Filled. Review the form before submitting.');
    } finally { login.username = login.password = ''; }
  } catch (error) {
    message(error.message);
    busy(false);
  }
}

function showEntries(list) {
  for (const entry of list) {
    const row = document.createElement('div');
    row.className = 'login';
    const signin = document.createElement('button');
    signin.className = 'signin';
    signin.textContent = entry.title;
    if (entry.username) {
      const small = document.createElement('small');
      small.textContent = entry.username;
      signin.append(small);
    }
    signin.title = 'Fill and sign in';
    const fillOnly = document.createElement('button');
    fillOnly.className = 'fillonly';
    fillOnly.textContent = 'Fill only';
    row.append(signin, fillOnly);
    entries.append(row);
    signin.addEventListener('click', () => signIn(entry, true));
    fillOnly.addEventListener('click', () => signIn(entry, false));
  }
}

// The form to add a login: `typed` saves what the page holds, otherwise
// Keyshoal generates the password for a sign-up form, suggests the owner's
// email as the username and also fills `fields` (the form's empty name and
// email fields) from the identity.
function showAdd(kind, username, fields = []) {
  add.hidden = false;
  document.getElementById('title').value = new URL(origin).hostname.replace(/^www\./, '');
  document.getElementById('username').value = kind === 'signup' && !username && me?.email ? me.email : username;
  const also = document.getElementById('also');
  if (kind === 'signup' && me && fields.length) {
    also.hidden = false;
    also.textContent = `Also fills this form’s ${listed(fields)}.`;
  }
  document.getElementById('password').textContent = kind === 'typed' ? '•••••••••• (from the page)' : 'Keyshoal generates 28 characters';
  document.getElementById('save').textContent = kind === 'typed' ? 'Save to Keyshoal' : 'Create, save and fill';
  add.addEventListener('submit', async event => {
    event.preventDefault();
    busy(true);
    const title = document.getElementById('title').value;
    const username = document.getElementById('username').value;
    try {
      if (kind === 'typed') {
        const typed = await page('readTyped', origin);
        if (!typed) throw new Error('The password on the page is gone. Type it again, then reopen Keyshoal.');
        try {
          const saved = await native({ action: 'create', origin, title, username, password: typed.password, form: typed.step });
          saved.password = '';
          add.hidden = true;
          message(`Saved “${saved.title}” in Keyshoal.`, 'Next time, Keyshoal fills it and signs in.', true);
        } finally { typed.password = ''; }
      } else {
        // The vault saves the login before the page gets the password.
        const saved = await native({ action: 'create', origin, title, username });
        try {
          add.hidden = true;
          if (await page('fillSignup', origin, saved, me)) {
            message(`Saved “${saved.title}” and filled the form.`, 'Finish signing up on the page. If you don’t create the account, delete the login in Keyshoal.', true);
          } else {
            message(`Saved “${saved.title}” in Keyshoal, but the sign-up form changed.`, 'Copy the password from Keyshoal.');
          }
        } finally { saved.password = ''; }
      }
      chrome.runtime.sendMessage({ refreshBadge: tab.id }).catch(() => {});
    } catch (error) {
      message(error.message);
      busy(false);
    }
  });
}

// Changes a login's password: generated for a change-password form, or the
// one typed on a sign-in form. The old password stays in the login's history.
async function change(entry, typed) {
  busy(true);
  try {
    if (typed) {
      const read = await page('readTyped', origin);
      if (!read) throw new Error('The password on the page is gone. Type it again, then reopen Keyshoal.');
      try {
        const saved = await native({ action: 'update', origin, id: entry.id, password: read.password });
        if (saved.unchanged) return message(`Keyshoal already has this password for “${entry.title}”.`);
        saved.password = saved.previous = '';
        message(`Updated “${saved.title}”.`, 'The old password is under Previous passwords in Keyshoal.', true);
      } finally { read.password = ''; }
    } else {
      const saved = await native({ action: 'update', origin, id: entry.id });
      try {
        if (await page('fillChange', origin, saved)) {
          message(`Saved a new password for “${saved.title}” and filled the form.`, 'Submit it on the page. If the site doesn’t take it, the old password is under Previous passwords in Keyshoal.', true);
        } else {
          message(`Saved a new password for “${saved.title}”, but the form changed.`, 'Copy it from Keyshoal. The old password is under Previous passwords.');
        }
      } finally { saved.password = saved.previous = ''; }
    }
    entries.replaceChildren();
    changes.replaceChildren();
  } catch (error) {
    message(error.message);
    busy(false);
  }
}

// Fills the owner's name and email into the page's one form for them.
function showIdentity(fields) {
  const button = document.createElement('button');
  button.className = 'fillidentity';
  button.textContent = fields.length === 1 && fields[0] === 'Email' ? 'Fill email' : 'Fill name and email';
  const small = document.createElement('small');
  small.textContent = [fullName(), me.email].filter(Boolean).join(' · ');
  button.append(small);
  button.title = `Fills ${listed(fields)}. Never submits.`;
  identityBox.append(button);
  button.addEventListener('click', async () => {
    busy(true);
    try {
      const count = await page('fillIdentity', origin, me);
      if (!count) throw new Error('The form changed. Nothing was filled.');
      identityBox.replaceChildren();
      message(count === 1 ? 'Filled 1 field.' : `Filled ${count} fields.`, 'Review the form before sending it.', true);
    } catch (error) {
      message(error.message);
    } finally { busy(false); }
  });
}

function showChanges(list, typed) {
  for (const entry of list) {
    const button = document.createElement('button');
    button.className = 'change';
    button.textContent = typed ? `Update “${entry.title}” with the typed password` : `Change password of “${entry.title}”`;
    button.addEventListener('click', () => change(entry, typed));
    changes.append(button);
  }
}

async function start() {
  [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const url = new URL(tab?.url ?? 'about:blank');
  if (url.protocol !== 'https:') return message('Visit the HTTPS website where you want to fill a login.');
  await chrome.scripting.executeScript({ target: { tabId: tab.id, frameIds: [0] }, files: ['page.js'] });
  const [found] = await chrome.scripting.executeScript({
    target: { tabId: tab.id, frameIds: [0] },
    args: [url.origin],
    func: origin => ({ origin: location.origin, page: globalThis.keyshoalPage.inspect(origin) })
  });
  if (!found?.documentId || found.result?.origin !== url.origin || !found.result.page) return message('The tab changed. Reopen Keyshoal.');
  ({ documentId } = found);
  origin = url.origin;
  const { signup, change: changeForm, typed, identity: form } = found.result.page;
  document.getElementById('site').textContent = origin;
  const { entries: logins, canAdd, hasIdentity } = await native({ action: 'list', origin });
  if (hasIdentity && ((form && !form.several) || (signup && canAdd && signup.identity.length) || (signup && canAdd && !signup.username))) {
    me = await native({ action: 'identity', origin }).catch(() => null);
  }
  showEntries(logins);
  const offerIdentity = me && form && !(signup && canAdd);
  if (offerIdentity && !form.several) showIdentity(form.fields);
  const known = new Set(logins.map(entry => entry.username));
  const typedLogin = typed && logins.find(entry => entry.username === typed.username);
  if (changeForm && canAdd && logins.length) {
    message('This page changes a password. Keyshoal makes the new one and keeps the old one.');
    entries.replaceChildren();
    showChanges(logins, false);
  } else if (typedLogin && canAdd) {
    message('Choose a login, or update it with the password you typed.');
    showChanges([typedLogin], true);
  } else if (signup && canAdd) {
    message(logins.length ? 'This page has a sign-up form. Choose a login, or create a new one.' : 'No saved login. This page has a sign-up form.');
    showAdd('signup', signup.username, signup.identity);
  } else if (typed && canAdd && !known.has(typed.username)) {
    message(logins.length ? 'Choose a login, or save the one you typed.' : 'No saved login. You’ve typed a password on this page.');
    showAdd('typed', typed.username);
  } else if (logins.length) {
    message('Choose a login. Keyshoal fills it and signs in.');
  } else if (hasIdentity && form?.several) {
    message('This page has more than one form for your name and email.', 'Click a field in the one to fill, then reopen Keyshoal.');
  } else if (offerIdentity) {
    message('This page has a form for your name and email.');
  } else {
    message('No saved login for this exact website.', (signup || typed) && !canAdd ? 'Saving logins from Chrome is turned off in Keyshoal’s settings.' : '');
  }
}
start().catch(error => message(error.message));
