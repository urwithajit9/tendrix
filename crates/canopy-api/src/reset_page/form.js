const form = document.getElementById("form");
const say = document.getElementById("say");
const token = new URLSearchParams(location.search).get("token");
// Out of the address bar and the history, now that it has been read.
history.replaceState(null, "", location.pathname);
form.onsubmit = async (event) => {
  event.preventDefault();
  const save = document.getElementById("save");
  save.disabled = true;
  say.textContent = "";
  try {
    const answer = await fetch(location.pathname, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ token, password: document.getElementById("password").value }),
    });
    if (answer.ok) {
      form.hidden = true;
      say.textContent = "Your password is changed. Sign in again on every device.";
      return;
    }
    const problem = await answer.json().catch(() => ({}));
    say.textContent = problem.detail || problem.title || "That did not work. Ask for a new link.";
  } catch {
    say.textContent = "Cannot reach Tendrix. Check your connection and try again.";
  }
  save.disabled = false;
};
