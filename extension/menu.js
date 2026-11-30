// The in-page Keyshoal menu: an extension page that inline.js shows in an
// iframe next to a sign-up form's password field. The page cannot read it or
// click in it. It takes a click only while Chrome reports it fully visible
// and unobscured (IntersectionObserver v2) for at least half a second, so a
// page cannot hide it under something else, fade it, or slide it under the
// pointer. The background worker does the work (background.js, `inline`).
const add = document.getElementById('add');
const save = document.getElementById('save');
const status = document.getElementById('status');
const close = document.getElementById('close');
const STEADY_MS = 500;

function message(text, done = false) {
  status.textContent = text;
  status.classList.toggle('done', done);
  close.hidden = false;
}
const ask = request => chrome.runtime.sendMessage(request);
close.addEventListener('click', () => ask({ inline: 'close' }));
addEventListener('keydown', event => { if (event.key === 'Escape') ask({ inline: 'close' }); });

// Since when the menu has been fully visible, or null.
let visibleSince = null;
const observer = new IntersectionObserver(([entry]) => {
  visibleSince = entry.isIntersecting && entry.isVisible === true ? (visibleSince ?? performance.now()) : null;
}, { trackVisibility: true, delay: 100, threshold: [0, 1] });
observer.observe(document.body);
const steady = () => visibleSince !== null && performance.now() - visibleSince >= STEADY_MS;

async function start() {
  const job = await ask({ inline: 'hello' });
  if (job?.error) return message(job.error);
  document.getElementById('site').textContent = job.title;
  document.getElementById('username').value = job.username;
  add.hidden = false;
  add.addEventListener('submit', async event => {
    event.preventDefault();
    // A submit by Enter in the username field counts as a click on the button.
    if (!event.isTrusted || !steady()) {
      status.textContent = 'Keyshoal can’t be seen clearly on this page. Use the Keyshoal button in the toolbar instead.';
      return;
    }
    save.disabled = true;
    const done = await ask({ inline: 'generate', title: job.title, username: document.getElementById('username').value })
      .catch(error => ({ error: error.message }));
    add.hidden = true;
    if (done?.error) return message(done.error);
    if (done.filled) message(`Saved “${done.title}” and filled the form. Finish signing up on the page.`, true);
    else message(`Saved “${done.title}” in Keyshoal, but the sign-up form changed. Copy the password from Keyshoal.`);
  });
}
start().catch(error => message(error.message));
