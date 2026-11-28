// The weigh-in. Swings the scale to whichever level someone picks. The page is complete without this,
// since the HTML already shows the Balanced result.
(function () {
  var needle = document.getElementById('needle');
  var value = document.getElementById('dial-value');
  var result = document.getElementById('weighin-result');
  var levels = Array.prototype.slice.call(document.querySelectorAll('.level'));
  var calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
  var shown = parseFloat(value.textContent);
  var frame = 0;

  function weighIn(weight) {
    needle.style.setProperty('--weight', weight);
    cancelAnimationFrame(frame);

    if (calm) {
      shown = weight;
      value.textContent = weight.toFixed(1);
      return;
    }

    var from = shown;
    var started = performance.now();
    function step(now) {
      // A frame's timestamp can be slightly earlier than the moment this started.
      var progress = Math.max(0, Math.min((now - started) / 800, 1));
      shown = from + (weight - from) * (1 - Math.pow(1 - progress, 3));
      value.textContent = shown.toFixed(1);
      if (progress < 1) frame = requestAnimationFrame(step);
    }
    frame = requestAnimationFrame(step);
  }

  function choose(level) {
    levels.forEach(function (other) {
      other.setAttribute('aria-pressed', other === level ? 'true' : 'false');
    });
    weighIn(parseFloat(level.dataset.mb));
    result.innerHTML = '<strong>' + level.dataset.smaller + '% smaller.</strong> Picture score ' + level.dataset.score + ' out of 100.';
  }

  levels.forEach(function (level) {
    level.addEventListener('click', function () { choose(level); });
  });

  // The page opened with the needle at the starting weight. Now it drops.
  if (!calm) {
    setTimeout(function () {
      var picked = levels.filter(function (level) { return level.getAttribute('aria-pressed') === 'true'; })[0];
      choose(picked);
    }, 650);
  }
})();

// Point the download buttons at the visitor's OS, with direct links to the other two underneath.
// Without JS, the page defaults to Windows with direct links for Mac and Linux right below.
(function () {
  var base = 'https://github.com/NessDan/flyweight/releases/latest/download/';
  var targets = {
    windows: {
      name: 'Windows',
      label: 'Download for Windows',
      url: base + 'FlyweightSetup.exe',
      size: '232 KB',
      note: 'Flyweight runs on ffmpeg, the free engine behind many video tools. If you don\'t have it, Flyweight offers to install it. Windows may warn you the first time you run the download, so <a href="#smartscreen">here\'s what to click</a>.'
    },
    mac: {
      name: 'Mac',
      label: 'Download for Mac',
      url: base + 'Flyweight-macOS.zip',
      size: '293 KB zip',
      note: 'Flyweight runs on ffmpeg, the free engine behind many video tools. Install it with <code>brew install ffmpeg</code> if you don\'t have it yet. macOS may warn you the first time you open the app, so <a href="#smartscreen">here\'s what to click</a>.'
    },
    linux: {
      name: 'Linux',
      label: 'Download for Linux',
      url: base + 'flyweight-linux-x86_64.tar.gz',
      size: '393 KB tar.gz',
      note: 'Flyweight runs on ffmpeg and GTK 4. Extract the archive and run <code>./flyweight --install</code> to add the launcher and right-click menus&mdash;no sudo needed.'
    }
  };

  var platform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || navigator.userAgent || '';
  var detected = 'windows';
  if (/mac/i.test(platform) && !/iphone|ipad|ipod/i.test(platform)) {
    detected = 'mac';
  } else if (/linux/i.test(platform) && !/android/i.test(platform)) {
    detected = 'linux';
  }
  if (detected === 'windows') return;

  var current = targets[detected];
  var hero = document.getElementById('hero-download');
  var nav = document.getElementById('nav-download');
  var finale = document.getElementById('finale-download');
  var sizeFact = document.getElementById('fact-size');
  var note = document.getElementById('hero-note');
  var others = document.getElementById('other-platforms');

  if (hero) {
    hero.href = current.url;
    var heroLabel = hero.querySelector('span');
    if (heroLabel) heroLabel.textContent = current.label;
  }
  if (nav) {
    nav.href = current.url;
    nav.setAttribute('aria-label', 'Download Flyweight for ' + current.name);
  }
  if (finale) {
    finale.href = current.url;
    finale.setAttribute('aria-label', 'Download Flyweight for ' + current.name);
  }
  if (sizeFact) sizeFact.textContent = current.size;
  if (note) note.innerHTML = current.note;

  if (others) {
    var order = ['windows', 'mac', 'linux'].filter(function (id) { return id !== detected; });
    others.innerHTML = 'Also for ' + order.map(function (id) {
      return '<a href="' + targets[id].url + '">' + targets[id].name + '</a>';
    }).join('<span aria-hidden="true"> &middot; </span>');
  }
})();
