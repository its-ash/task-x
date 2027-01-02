(function () {
  var root = document.documentElement;
  root.classList.add('js-ready');
  try {
    var saved = localStorage.getItem('nova-theme');
    if (saved === 'light' || saved === 'dark') {
      root.dataset.theme = saved;
    }
  } catch (e) {
    /* Storage unavailable */
  }
})();
