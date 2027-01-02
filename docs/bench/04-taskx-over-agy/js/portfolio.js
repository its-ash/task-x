(function () {
  document.addEventListener('DOMContentLoaded', function () {
    var filterBar = document.getElementById('portfolio-filters');
    var grid = document.getElementById('portfolio-grid');
    var statusEl = document.getElementById('portfolio-status');
    var searchInput = document.getElementById('portfolio-search');

    if (!filterBar || !grid || !window.NOVA_DATA || !window.NovaUI) return;

    var projects = window.NOVA_DATA.projects;
    var categories = window.NOVA_DATA.categories;
    var params = new URLSearchParams(window.location.search);
    var initialCat = params.get('category') || 'all';
    var validIds = categories.map(function (c) {
      return c.id;
    });
    var activeCategory = validIds.indexOf(initialCat) !== -1 ? initialCat : 'all';
    var query = '';

    function countForCategory(catId) {
      if (catId === 'all') return projects.length;
      return projects.filter(function (p) {
        return p.category === catId;
      }).length;
    }

    function renderFilters() {
      filterBar.innerHTML = categories
        .map(function (cat) {
          var pressed = cat.id === activeCategory;
          return (
            '<button type="button" class="segment-btn" data-filter="' +
            cat.id +
            '" aria-pressed="' +
            String(pressed) +
            '">' +
            '<span>' +
            window.NovaUI.escapeHtml(cat.label) +
            '</span>' +
            '<span class="segment-count">' +
            countForCategory(cat.id) +
            '</span>' +
            '</button>'
          );
        })
        .join('');
    }

    function renderProjects() {
      var term = query.trim().toLowerCase();
      var matches = projects.filter(function (project) {
        var catOk = activeCategory === 'all' || project.category === activeCategory;
        if (!catOk) return false;
        if (!term) return true;
        var haystack = [
          project.title,
          project.client,
          project.categoryLabel,
          project.summary,
          project.deliverables.join(' ')
        ]
          .join(' ')
          .toLowerCase();
        return haystack.indexOf(term) !== -1;
      });

      var activeCatObj = categories.find(function (c) {
        return c.id === activeCategory;
      });
      var label = activeCatObj ? activeCatObj.label : 'All work';

      if (statusEl) {
        statusEl.textContent =
          'Showing ' +
          matches.length +
          ' of ' +
          projects.length +
          ' projects in ' +
          label +
          (term ? ' matching "' + query.trim() + '"' : '') +
          '.';
      }

      if (!matches.length) {
        grid.innerHTML =
          '<div class="portfolio-empty">' +
          '  <h3>No matching case studies</h3>' +
          '  <p>Try another keyword or clear your active discipline filter to browse all six projects.</p>' +
          '  <button type="button" class="btn btn-secondary" id="portfolio-reset-btn">Reset filters</button>' +
          '</div>';
        var resetBtn = document.getElementById('portfolio-reset-btn');
        if (resetBtn) {
          resetBtn.addEventListener('click', function () {
            activeCategory = 'all';
            query = '';
            if (searchInput) searchInput.value = '';
            renderFilters();
            renderProjects();
          });
        }
        return;
      }

      grid.innerHTML = matches
        .map(function (project, index) {
          return window.NovaUI.renderProjectCard(project, { eager: index < 2 });
        })
        .join('');

      grid.querySelectorAll('.reveal').forEach(function (card) {
        card.classList.add('is-visible');
      });
    }

    filterBar.addEventListener('click', function (event) {
      var btn = event.target.closest('[data-filter]');
      if (!btn) return;
      activeCategory = btn.getAttribute('data-filter') || 'all';
      renderFilters();
      renderProjects();
    });

    if (searchInput) {
      searchInput.addEventListener('input', function () {
        query = searchInput.value;
        renderProjects();
      });
    }

    renderFilters();
    renderProjects();
  });
})();
