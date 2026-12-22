// The valve lease, as the spec has it (SAF-007): opened for 90 s, renewed
// every 30 s by the hub, closed by the controller itself when it runs out.
{
  const LEASE = 90, RENEW = 30, SPEED = 10, TICK_MS = 100;
  const $ = (id) => document.getElementById(id);
  const scene = $("scene");
  let left, hub, leak, open;

  function say(text) { $("say").textContent = text; }

  function draw() {
    $("count").textContent = Math.ceil(left);
    $("lease").setAttribute("width", (186 * left) / LEASE);
    $("lease").setAttribute("fill", hub ? "#1b6450" : "#b9431b");
    $("valve").textContent = open ? "Valve open" : "Valve closed";
    $("hubstate").textContent = !hub ? "No power" : leak ? "Locked out" : "Renewing lease";
    $("led").setAttribute("fill", hub ? "#3fae6a" : "#8a958c");
    $("cord").style.display = hub ? "" : "none";
    $("guardtext").textContent = leak ? "Leak sensor: wet" : "Leak sensor: dry";
    $("guard").setAttribute("fill", leak ? "#d8431a" : "#3fae6a");
    scene.classList.toggle("shut", !open);
    scene.classList.toggle("leak", leak);
    $("hub").hidden = !open || !hub;
    $("leak").hidden = !open || !hub;
    $("reset").hidden = open && hub;
  }

  function start() {
    left = LEASE; hub = true; leak = false; open = true;
    say("The hub renews the lease every 30 seconds, so the water keeps running.");
    draw();
  }

  $("hub").onclick = () => {
    hub = false;
    say("The hub is dead. Nothing can renew the lease, so it is running out.");
    draw();
    $("reset").focus();
  };
  $("leak").onclick = () => {
    leak = true; open = false; left = 0;
    say("The leak sensor is wet. The valve closed at once, and it stays closed until a person says the leak is fixed.");
    draw();
    $("reset").focus();
  };
  $("reset").onclick = () => { start(); $("hub").focus(); };

  setInterval(() => {
    if (!open) return;
    left = Math.max(0, left - (SPEED * TICK_MS) / 1000);
    if (hub && left <= LEASE - RENEW) left = LEASE;
    if (left === 0) {
      open = false;
      say("The lease ran out and the controller closed the valve by itself. No hub, no internet and no person needed.");
    }
    draw();
  }, TICK_MS);
  start();

  // The table in the page holds the figures; with JavaScript it becomes bars.
  const gardens = [...document.querySelectorAll("#bars tbody tr")].map((r) => [...r.cells].map((c) => c.textContent));
  const max = Math.max(...gardens.flatMap(([, a, b]) => [+a, +b]));
  const row = (who, litres, us) =>
    `<div class="b-row${us ? " us" : ""}"><span>${who}</span><div class="b-track"><span class="b-fill" style="width:${(litres / max) * 85}%"></span><span>${litres} L</span></div></div>`;
  $("bars").innerHTML = gardens
    .map(([name, a, b]) => `<div class="garden"><h3>${name}</h3>${row("Tendrix", a, true)}${row("Daily timer", b)}</div>`)
    .join("");

  $("form").onsubmit = (e) => {
    e.preventDefault();
    const ok = $("email").checkValidity();
    $("email").setAttribute("aria-invalid", String(!ok));
    $("formsay").textContent = ok
      ? "Design preview: your address was not sent or saved."
      : "Enter an email address like name@example.com.";
  };
}
