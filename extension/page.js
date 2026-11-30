// Keyshoal's page helpers. The popup injects this file into the top frame of
// the active tab with chrome.scripting, so it runs in the extension's
// isolated world: the page cannot read or call it. Every function checks
// again that it runs in the HTTPS top frame of the expected origin, and works
// only on visible fields in a form that posts to that origin.
//
// Form memory (a "step") describes fields by their id, name, autocomplete
// and type attributes and buttons also by their label, never by value. The
// desktop app stores it in the vault; this file never keeps anything.
//
// The owner's identity (first name, last name, email) fills only empty,
// visible fields of one form, and only when the popup asks: a page never
// gets it on its own.
'use strict';

globalThis.keyshoalPage ??= (() => {
  const here = origin => window === window.top && location.protocol === 'https:' && location.origin === origin;
  const tokens = field => (field.getAttribute('autocomplete') ?? '').toLowerCase().split(/\s+/).filter(Boolean);
  const has = (field, token) => tokens(field).includes(token);
  const visible = field => {
    if (field.matches(':disabled') || field.readOnly || field.hidden || field.closest('[inert]')) return false;
    const { visibility, display, opacity } = getComputedStyle(field);
    return visibility === 'visible' && display !== 'none' && opacity !== '0' && field.getClientRects().length > 0;
  };
  const passwords = () => [...document.querySelectorAll('input[type="password"]')].filter(visible);
  const textual = field => field instanceof HTMLInputElement && ['text', 'email', 'tel'].includes(field.type) && visible(field);
  // A form is usable when it and every submit button post to this origin.
  const sameOrigin = form => {
    const external = value => {
      try { return new URL(value || location.href, document.baseURI).origin !== location.origin; }
      catch { return true; }
    };
    const submitters = [...form.elements].filter(element => element.hasAttribute('formaction') && !element.disabled);
    return !external(form.getAttribute('action')) && !submitters.some(element => external(element.getAttribute('formaction')));
  };
  const submitButtons = form => [...form.elements].filter(element =>
    ((element instanceof HTMLButtonElement && element.type === 'submit') ||
     (element instanceof HTMLInputElement && ['submit', 'image'].includes(element.type))) && visible(element));
  const label = element => (element instanceof HTMLInputElement ? element.value : element.textContent).trim().replace(/\s+/g, ' ');
  // Long values are left out, so a request stays well under the host's 4 KiB.
  const clip = value => new TextEncoder().encode(value).length <= 128 ? value : '';
  const describe = element => element ? {
    id: clip(element.id), name: clip(element.getAttribute('name') ?? ''),
    autocomplete: clip(element.getAttribute('autocomplete') ?? ''), type: clip(element.type),
    text: element instanceof HTMLInputElement && element.type !== 'submit' ? '' : clip(label(element))
  } : null;
  // The one candidate a remembered field names, or null.
  const find = (memory, candidates) => {
    if (!memory) return null;
    const one = list => list.length === 1 ? list[0] : null;
    if (memory.id) { const found = one(candidates.filter(element => element.id === memory.id)); if (found) return found; }
    if (memory.name) { const found = one(candidates.filter(element => element.getAttribute('name') === memory.name)); if (found) return found; }
    if (memory.autocomplete) {
      const found = one(candidates.filter(element => element.getAttribute('autocomplete') === memory.autocomplete && element.type === memory.type));
      if (found) return found;
    }
    if (memory.text) { const found = one(candidates.filter(element => label(element) === memory.text)); if (found) return found; }
    if (!memory.id && !memory.name && !memory.autocomplete && !memory.text) return one(candidates.filter(element => element.type === memory.type));
    return null;
  };
  const set = (field, value) => Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(field, value);
  // Sets every field first, then sends the events a page handles.
  const put = pairs => {
    for (const [field, value] of pairs) set(field, value);
    for (const [field] of pairs) {
      field.dispatchEvent(new Event('input', { bubbles: true }));
      field.dispatchEvent(new Event('change', { bubbles: true }));
    }
  };
  // Clicks the button after the page has handled the input events.
  const submitSoon = button => setTimeout(() => { if (button.isConnected && visible(button)) button.click(); }, 60);

  // The sign-in step: the password field, the username field and the submit
  // button. `memory` is the remembered sign-in step, if any. `matched` says
  // the remembered step found every field it names.
  function signin(memory) {
    const all = passwords();
    // The username field the rules pick: the one marked "username", or the
    // only text field before the password.
    const guess = (form, password) => {
      const fields = [...form.elements].filter(textual);
      const named = fields.filter(field => has(field, 'username'));
      const previous = fields.filter(field => field.compareDocumentPosition(password) & Node.DOCUMENT_POSITION_FOLLOWING);
      return named.length === 1 ? named[0] : named.length === 0 && previous.length === 1 ? previous[0] : null;
    };
    if (memory?.password) {
      const password = find(memory.password, all);
      const form = password?.form;
      if (form && sameOrigin(form) && !form.querySelector('input[autocomplete~="new-password" i]')) {
        const username = memory.username ? find(memory.username, [...form.elements].filter(textual)) : guess(form, password);
        const submit = memory.submit ? find(memory.submit, submitButtons(form)) : null;
        if ((!memory.username || username) && (!memory.submit || submit)) return { form, password, username, submit, matched: true };
      }
    }
    const marked = all.filter(field => has(field, 'current-password'));
    const password = marked.length === 1 ? marked[0] :
      marked.length === 0 && all.length === 1 && !tokens(all[0]).some(value => ['new-password', 'one-time-code'].includes(value)) ? all[0] : null;
    const form = password?.form;
    if (!form || form.querySelector('input[autocomplete~="new-password" i]') || !sameOrigin(form)) return null;
    const buttons = submitButtons(form);
    return { form, password, username: guess(form, password), submit: buttons.length === 1 ? buttons[0] : null, matched: false };
  }

  // The first page of a two-step sign-in: a username field and its button,
  // with no password field anywhere on the page.
  function identifier(memory) {
    if (passwords().length) return null;
    const fields = [...document.querySelectorAll('input')].filter(field => textual(field) && field.form && sameOrigin(field.form));
    if (memory?.username) {
      const username = find(memory.username, fields);
      const submit = username && memory.submit ? find(memory.submit, submitButtons(username.form)) : null;
      if (username && (!memory.submit || submit)) return { username, submit, matched: true };
    }
    const named = fields.filter(field => has(field, 'username'));
    if (named.length !== 1) return null;
    const buttons = submitButtons(named[0].form);
    return { username: named[0], submit: buttons.length === 1 ? buttons[0] : null, matched: false };
  }

  // The step to remember: only one found without memory, and only a whole
  // one, with its single submit button, so a worse guess never replaces it.
  const learned = step => step.matched || !step.submit ? null :
    { username: describe(step.username), password: describe(step.password), submit: describe(step.submit) };

  // Words that say what a form is for, in its buttons, its attributes, the
  // password field's attributes, the page's path or its title.
  const SIGNUP = /sign[\s_-]?up|regist|create[\s_-]?(?:an?[\s_-]?|your[\s_-]?|new[\s_-]?)?account|join|get[\s_-]?started|enrol/i;
  const SIGNIN = /sign[\s_-]?in|log[\s_-]?in|log[\s_-]?on|forgot|reset/i;
  const attributes = element => ['id', 'name', 'action', 'class'].map(name => element.getAttribute(name) ?? '').join(' ');
  // One unmarked password field is a sign-up form only when the form says
  // so; signs of a sign-in form win.
  function looksLikeSignup(form, field) {
    if (/new|confirm|regist|sign[\s_-]?up|create/i.test(attributes(field))) return true;
    const buttons = submitButtons(form).map(label).join(' ');
    if (SIGNIN.test(buttons)) return false;
    if (SIGNUP.test(buttons)) return true;
    if ([...form.elements].some(element => ['given-name', 'family-name', 'name', 'bday', 'tel', 'new-username']
      .some(token => has(element, token)))) return true;
    const where = attributes(form) + ' ' + location.pathname;
    if (SIGNIN.test(where)) return false;
    if (SIGNUP.test(where)) return true;
    return SIGNUP.test(document.title) && !SIGNIN.test(document.title);
  }
  // The password fields of `form` that take the new password: its
  // new-password fields, or, when none is marked, its one or two unmarked
  // password fields. Null when the form is not a sign-up form.
  function signupPasswords(form, all) {
    const mine = all.filter(field => field.form === form);
    const fresh = mine.filter(field => has(field, 'new-password'));
    if (fresh.length) return fresh.length <= 2 && fresh.length === mine.length ? fresh : null;
    if (mine.some(field => tokens(field).some(token => ['current-password', 'one-time-code'].includes(token)))) return null;
    if (mine.some(field => /current|old/i.test(attributes(field)))) return null;
    if (mine.length === 2) return mine;
    return mine.length === 1 && looksLikeSignup(form, mine[0]) ? mine : null;
  }

  // The sign-up form: the one form whose password fields take a new password
  // (see signupPasswords) and that posts to this origin.
  function signup() {
    const all = passwords();
    const forms = [...new Set(all.map(field => field.form).filter(Boolean))].filter(sameOrigin);
    const found = forms.map(form => ({ form, passwords: signupPasswords(form, all) })).filter(item => item.passwords);
    if (found.length !== 1) return null;
    const { form, passwords: fresh } = found[0];
    const fields = [...form.elements].filter(textual);
    const pick = list => list.length === 1 ? list[0] : null;
    const username = pick(fields.filter(field => has(field, 'username'))) ?? pick(fields.filter(field => has(field, 'email'))) ??
      pick(fields.filter(field => field.type === 'email')) ??
      pick(fields.filter(field => field.compareDocumentPosition(fresh[0]) & Node.DOCUMENT_POSITION_FOLLOWING));
    return { form, passwords: fresh, username };
  }

  // Identity fields: what kind of value a text field takes, or null. The
  // autocomplete token decides when there is one; otherwise an exact id or
  // name, or the field's label, and for email the field's type.
  const NAMES = {
    given: /^(first[ _-]?name|fname|given[ _-]?name|forename)$/,
    family: /^(last[ _-]?name|lname|family[ _-]?name|surname)$/,
    full: /^(name|full[ _-]?name|your[ _-]?name)$/,
    email: /^(e-?mail|e-?mail[ _-]?address|your[ _-]?email)$/
  };
  const TOKENS = { 'given-name': 'given', 'family-name': 'family', name: 'full', email: 'email' };
  // Autocomplete tokens that name some other value: such a field is never an identity field.
  const OTHER = /^(username|one-time-code|new-password|current-password|tel|street-address|address-|country|postal-code|cc-|organization|honorific-|additional-name|nickname|bday|sex|url|photo|impp|transaction-|language|webauthn)/;
  // A visible field can still be a trap: too small to see, or moved off the page.
  const onPage = field => {
    const box = field.getBoundingClientRect();
    return box.width >= 4 && box.height >= 4 && box.right + scrollX > 0 && box.bottom + scrollY > 0;
  };
  function kind(field) {
    if (!textual(field) || !onPage(field)) return null;
    const words = tokens(field);
    for (const word of words) if (TOKENS[word]) return TOKENS[word];
    if (words.some(word => OTHER.test(word))) return null;
    const labels = [...(field.labels ?? [])].map(label => label.textContent.trim().replace(/\s*\*$/, ''));
    const keys = [field.id, field.getAttribute('name') ?? '', ...labels].map(text => text.toLowerCase().trim()).filter(Boolean);
    for (const [name, pattern] of Object.entries(NAMES)) if (keys.some(key => pattern.test(key))) return name;
    return field.type === 'email' ? 'email' : null;
  }
  // The identity fields of the one form to fill: { form, fields: {kind: field} }.
  // Fields outside any form count as one group. With several groups, the
  // one holding the focused field; otherwise none. A kind with two fields
  // in the group is left out. A sign-in or sign-up form (one with a
  // password field) counts only as `only`: that form's fields.
  function identity(only) {
    const groups = new Map();
    const secret = new Set(passwords().map(field => field.form ?? document));
    for (const field of document.querySelectorAll('input')) {
      const found = kind(field);
      const key = field.form ?? document;
      if (!found || (field.form && !sameOrigin(field.form)) || (key !== only && secret.has(key))) continue;
      if (!groups.has(key)) groups.set(key, []);
      groups.get(key).push([found, field]);
    }
    let key = only !== undefined ? (groups.has(only) ? only : null) : groups.size === 1 ? [...groups.keys()][0] : null;
    if (!key && only !== undefined) return null;
    if (!key) {
      const focused = document.activeElement;
      key = [...groups.keys()].find(group => group === document ? focused && !focused.form && focused.matches?.('input') : group.contains(focused)) ?? null;
    }
    if (!key) return groups.size ? { form: null, fields: {}, several: true } : null;
    const fields = {};
    for (const name of Object.keys(NAMES)) {
      const list = groups.get(key).filter(([found]) => found === name).map(([, field]) => field);
      if (list.length === 1) fields[name] = list[0];
    }
    return { form: key === document ? null : key, fields, several: false };
  }
  // The pairs that put `me` into the empty fields, leaving out `skip`.
  function identityPairs(found, me, skip = []) {
    const full = [me.given, me.family].filter(Boolean).join(' ');
    const { given, family, full: whole, email } = found.fields;
    const pairs = [];
    if (given && me.given) pairs.push([given, me.given]);
    if (family && me.family) pairs.push([family, me.family]);
    if (whole && full && !given && !family) pairs.push([whole, full]);
    if (email && me.email) pairs.push([email, me.email]);
    return pairs.filter(([field]) => !skip.includes(field) && !field.value);
  }
  const LABELS = { given: 'First name', family: 'Last name', full: 'Name', email: 'Email' };
  const describeIdentity = (found, skip = []) => Object.entries(found.fields)
    .filter(([name, field]) => !skip.includes(field) && !field.value && !(name === 'full' && (found.fields.given || found.fields.family)))
    .map(([name]) => LABELS[name]);

  // The change-password form: one form with exactly one other password field
  // (the current password) and one or two new-password fields.
  function change() {
    const all = passwords();
    const fresh = all.filter(field => has(field, 'new-password'));
    const form = fresh[0]?.form;
    if (!form || fresh.some(field => field.form !== form) || fresh.length > 2 || !sameOrigin(form)) return null;
    const current = all.filter(field => field.form === form && !fresh.includes(field));
    if (current.length !== 1 || tokens(current[0]).includes('one-time-code')) return null;
    return { form, current: current[0], passwords: fresh };
  }

  return {
    /** The password fields of the page's sign-up form, for the in-page icon, and its username field. */
    signupFields(origin) {
      if (!here(origin)) return null;
      const form = signup();
      return form ? { passwords: form.passwords, username: form.username } : null;
    },

    /** What the popup can offer on this page. Reads no password. */
    inspect(origin) {
      if (!here(origin)) return null;
      const login = signin(null);
      const fresh = signup();
      const me = identity();
      const inSignup = fresh ? identity(fresh.form) : null;
      return {
        signup: fresh ? {
          username: fresh.username?.value ?? '',
          identity: inSignup ? describeIdentity(inSignup, [fresh.username]) : []
        } : null,
        // Names of the empty-or-not identity fields the popup can fill, or
        // `several` when it can't tell which form.
        identity: me && (me.several || describeIdentity(me).length) ? { fields: describeIdentity(me), several: me.several } : null,
        change: !!change(),
        typed: login && login.password.value ? { username: login.username?.value ?? '' } : null
      };
    },

    /** Fills a change-password form: the old password, then the new one twice. Never submits. */
    fillChange(origin, login) {
      if (!here(origin)) return false;
      const form = change();
      if (!form) return false;
      put([[form.current, login.previous], ...form.passwords.map(field => [field, login.password])]);
      return true;
    },

    /**
     * Fills a login. With `submit`, also submits when the remembered form
     * matched, or when the page has exactly one submit button. A
     * username-only first step is filled and continued; the popup then calls
     * `continueSignin`. Returns what it did, and the step to remember when
     * it was found without memory.
     */
    fill(origin, login, submit) {
      if (!here(origin)) return { filled: null };
      const step = signin(login.form?.signin);
      if (step) {
        put([...(step.username ? [[step.username, login.username]] : []), [step.password, login.password]]);
        const send = submit && step.submit;
        if (send) submitSoon(step.submit);
        return { filled: 'signin', submitted: !!send, learn: learned(step) };
      }
      const first = identifier(login.form?.identifier);
      if (first) {
        put([[first.username, login.username]]);
        const send = submit && first.submit;
        if (send) submitSoon(first.submit);
        return { filled: 'identifier', submitted: !!send, learn: learned({ ...first, password: null }) };
      }
      return { filled: null };
    },

    /** After a first step in the same page: waits up to 10 s for the password field. */
    async continueSignin(origin, login, submit) {
      const until = Date.now() + 10_000;
      while (Date.now() < until) {
        await new Promise(resolve => setTimeout(resolve, 150));
        if (!here(origin)) return { filled: null };
        const step = signin(login.form?.signin);
        if (!step) continue;
        const pairs = [[step.password, login.password]];
        if (step.username && !step.username.value) pairs.unshift([step.username, login.username]);
        put(pairs);
        const send = submit && step.submit;
        if (send) submitSoon(step.submit);
        return { filled: 'signin', submitted: !!send, learn: learned(step) };
      }
      return { filled: null };
    },

    /**
     * Fills a sign-up form with a new login, and with `me` (the owner's
     * identity, or null) its empty name and email fields. Never submits.
     */
    fillSignup(origin, login, me = null) {
      if (!here(origin)) return false;
      const form = signup();
      if (!form) return false;
      const found = me ? identity(form.form) : null;
      const extra = found ? identityPairs(found, me, [form.username]) : [];
      put([...(form.username ? [[form.username, login.username]] : []), ...extra, ...form.passwords.map(field => [field, login.password])]);
      return true;
    },

    /** Fills the owner's name and email into the empty fields of one form. Never submits. Returns how many. */
    fillIdentity(origin, me) {
      if (!here(origin)) return 0;
      const found = identity();
      if (!found || found.several) return 0;
      const pairs = identityPairs(found, me);
      put(pairs);
      return pairs.length;
    },

    /** The login typed into the sign-in form, to save it, and its step. */
    readTyped(origin) {
      if (!here(origin)) return null;
      const step = signin(null);
      if (!step?.password.value) return null;
      return { username: step.username?.value ?? '', password: step.password.value, step: learned(step) };
    }
  };
})();
