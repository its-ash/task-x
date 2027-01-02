(function () {
  document.addEventListener('DOMContentLoaded', function () {
    var grid = document.getElementById('services-grid');
    var toggle = document.getElementById('billing-toggle');
    var announce = document.getElementById('billing-announce');

    if (!grid || !window.NOVA_DATA || !window.NovaUI) return;

    var mode = 'fixed';

    function renderServices() {
      grid.innerHTML = window.NOVA_DATA.services
        .map(function (service) {
          var price = mode === 'fixed' ? service.fixedPrice : service.retainerPrice;
          var cadence = mode === 'fixed' ? service.fixedCadence : service.retainerCadence;
          var featuredCls = service.featured ? ' service-card-featured' : '';
          var badgeCls = service.featured ? 'badge badge-accent' : 'badge';
          var btnCls = service.featured ? 'btn btn-primary' : 'btn btn-secondary';

          var deliverablesHtml = service.deliverables
            .map(function (item) {
              return (
                '<li>' +
                window.NovaUI.ICONS.check +
                '<span>' +
                window.NovaUI.escapeHtml(item) +
                '</span></li>'
              );
            })
            .join('');

          return (
            '<article class="service-card' +
            featuredCls +
            '" id="' +
            window.NovaUI.escapeHtml(service.id) +
            '">' +
            '  <div class="service-card-head">' +
            '    <div class="service-card-top">' +
            '      <span class="' +
            badgeCls +
            '">' +
            window.NovaUI.escapeHtml(service.tag) +
            '</span>' +
            '      <span class="mono-label tabular">' +
            window.NovaUI.escapeHtml(service.timeline) +
            '</span>' +
            '    </div>' +
            '    <h3>' +
            window.NovaUI.escapeHtml(service.name) +
            '</h3>' +
            '    <p>' +
            window.NovaUI.escapeHtml(service.summary) +
            '</p>' +
            '  </div>' +
            '  <div class="service-price-row">' +
            '    <span class="service-price">' +
            window.NovaUI.escapeHtml(price) +
            '</span>' +
            '    <span class="service-cadence">' +
            window.NovaUI.escapeHtml(cadence) +
            '</span>' +
            '  </div>' +
            '  <ul class="service-deliverables">' +
            deliverablesHtml +
            '</ul>' +
            '  <a class="' +
            btnCls +
            '" href="contact.html?service=' +
            encodeURIComponent(service.id) +
            '">Request proposal ' +
            window.NovaUI.ICONS.arrowRight +
            '</a>' +
            '</article>'
          );
        })
        .join('');
    }

    if (toggle) {
      toggle.addEventListener('click', function (event) {
        var btn = event.target.closest('[data-billing]');
        if (!btn) return;
        mode = btn.getAttribute('data-billing') === 'retainer' ? 'retainer' : 'fixed';
        toggle.querySelectorAll('[data-billing]').forEach(function (item) {
          var active = item.getAttribute('data-billing') === mode;
          item.setAttribute('aria-pressed', String(active));
        });
        renderServices();
        if (announce) {
          announce.textContent =
            mode === 'retainer'
              ? 'Showing monthly retainer pricing.'
              : 'Showing fixed-scope project pricing.';
        }
      });
    }

    renderServices();
  });
})();
