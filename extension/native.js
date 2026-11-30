// The one way the extension reaches the desktop app: a native message to the
// relay registered as com.keyshoal.desktop. The app answers; nothing is kept.
export async function native(request) {
  let response;
  try { response = await chrome.runtime.sendNativeMessage('com.keyshoal.desktop', request); }
  catch { throw new Error('Cannot reach Keyshoal. Check the native host installation and open the desktop app.'); }
  if (!response || response.error) throw new Error(response?.error ?? 'Keyshoal did not respond.');
  return response;
}
