(function () {
  document.addEventListener('DOMContentLoaded', function () {
    var form = document.getElementById('contact-form');
    var statusBanner = document.getElementById('contact-status');
    var copyEmailBtn = document.getElementById('copy-email-btn');

    if (copyEmailBtn) {
      copyEmailBtn.addEventListener('click', function () {
        var email = 'hello@novastudio.design';
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(email).then(
            function () {
              if (window.NovaUI) window.NovaUI.showToast('Copied hello@novastudio.design');
            },
            function () {
              if (window.NovaUI) window.NovaUI.showToast('Email: ' + email);
            }
          );
        } else if (window.NovaUI) {
          window.NovaUI.showToast('Email: ' + email);
        }
      });
    }

    if (!form) return;

    /* Pre-select service from URL query param (?service=product) */
    var params = new URLSearchParams(window.location.search);
    var requestedService = params.get('service');
    var serviceSelect = form.elements.namedItem('service');
    if (requestedService && serviceSelect) {
      var match = Array.from(serviceSelect.options).some(function (opt) {
        return opt.value === requestedService;
      });
      if (match) {
        serviceSelect.value = requestedService;
      }
    }

    var validators = {
      name: function (val) {
        if (!val.trim()) return 'Enter your full name.';
        if (val.trim().length < 2) return 'Name must be at least 2 characters.';
        return '';
      },
      email: function (val) {
        if (!val.trim()) return 'Enter your work email address.';
        if (!/^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/.test(val.trim())) {
          return 'Enter a valid email address (for example, alex@company.com).';
        }
        return '';
      },
      service: function (val) {
        if (!val) return 'Select the primary service you need help with.';
        return '';
      },
      message: function (val) {
        if (!val.trim()) return 'Share a short overview of your project goals and timeline.';
        if (val.trim().length < 20) {
          return 'Add at least 20 characters so our team can prepare a useful response.';
        }
        return '';
      }
    };

    function setFieldError(name, errorMessage) {
      var field = form.elements.namedItem(name);
      var errorSlot = document.getElementById('error-' + name);
      if (field) {
        if (errorMessage) {
          field.setAttribute('aria-invalid', 'true');
        } else {
          field.removeAttribute('aria-invalid');
        }
      }
      if (errorSlot) {
        errorSlot.textContent = errorMessage;
      }
    }

    function validateField(name) {
      var field = form.elements.namedItem(name);
      if (!field || !validators[name]) return true;
      var msg = validators[name](field.value);
      setFieldError(name, msg);
      return !msg;
    }

    Object.keys(validators).forEach(function (fieldName) {
      var field = form.elements.namedItem(fieldName);
      if (!field) return;
      field.addEventListener('blur', function () {
        validateField(fieldName);
      });
      field.addEventListener('input', function () {
        if (field.getAttribute('aria-invalid') === 'true') {
          validateField(fieldName);
        }
      });
    });

    form.addEventListener('submit', function (event) {
      event.preventDefault();
      var fieldNames = ['name', 'email', 'service', 'message'];
      var firstInvalid = null;

      fieldNames.forEach(function (name) {
        var ok = validateField(name);
        if (!ok && !firstInvalid) {
          firstInvalid = form.elements.namedItem(name);
        }
      });

      var budgetChecked = form.querySelector('input[name="budget"]:checked');
      var budgetError = document.getElementById('error-budget');
      if (!budgetChecked) {
        if (budgetError) budgetError.textContent = 'Select an estimated project budget range.';
        if (!firstInvalid) firstInvalid = form.querySelector('input[name="budget"]');
      } else if (budgetError) {
        budgetError.textContent = '';
      }

      if (firstInvalid) {
        if (statusBanner) {
          statusBanner.hidden = false;
          statusBanner.className = 'form-status-banner is-error';
          statusBanner.innerHTML =
            '<strong>Review the highlighted fields before sending.</strong>' +
            '<span>Your entered details have been kept intact.</span>';
        }
        firstInvalid.focus();
        return;
      }

      var submitter = form.querySelector('button[type="submit"]');
      var senderName = form.elements.namedItem('name').value.trim();
      var senderEmail = form.elements.namedItem('email').value.trim();
      var refCode = 'NV-' + String(Math.floor(1000 + Math.random() * 9000));

      if (submitter) {
        submitter.disabled = true;
        submitter.textContent = 'Sending inquiry...';
      }

      setTimeout(function () {
        if (statusBanner) {
          statusBanner.hidden = false;
          statusBanner.className = 'form-status-banner is-success';
          statusBanner.innerHTML =
            '<strong>Inquiry received (' +
            refCode +
            ').</strong>' +
            '<span>Thank you, ' +
            (window.NovaUI ? window.NovaUI.escapeHtml(senderName) : senderName) +
            '. We sent a copy to ' +
            (window.NovaUI ? window.NovaUI.escapeHtml(senderEmail) : senderEmail) +
            ' and will reply within one business day.</span>';
        }
        form.reset();
        fieldNames.forEach(function (name) {
          setFieldError(name, '');
        });
        if (budgetError) budgetError.textContent = '';
        if (submitter) {
          submitter.disabled = false;
          submitter.innerHTML =
            'Send inquiry ' + (window.NovaUI ? window.NovaUI.ICONS.arrowRight : '');
        }
        if (window.NovaUI) {
          window.NovaUI.showToast('Project inquiry sent (' + refCode + ')');
        }
      }, 260);
    });
  });
})();
