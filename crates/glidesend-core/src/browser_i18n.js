(function () {
  "use strict";
  var catalog = /* CATALOG */ {};
  var has = function (object, key) {
    return Object.prototype.hasOwnProperty.call(object, key);
  };
  var tag = (navigator.language || "en").split(/[.@]/)[0].replace(/_/g, "-").toLowerCase();
  var language = tag.split("-")[0];
  if (!has(catalog, tag)) {
    if (language === "zh") {
      tag = /-hk$/.test(tag) ? "zh-hk" : /-(hant|tw|mo)(-|$)/.test(tag) ? "zh-tw" : "zh-cn";
    } else if (language === "sr") {
      tag = /-latn(-|$)/.test(tag) ? "sr" : "sr-cyrl";
    } else if (language === "pt" && /-br$/.test(tag)) {
      tag = "pt-br";
    } else {
      var defaults = { es: "es-es", fil: "fil-ph", tl: "fil-ph", pt: "pt-pt", iw: "he" };
      tag = defaults[language] || language;
    }
  }
  if (!has(catalog, tag)) tag = "en";
  if (["ar", "fa", "he", "ur"].indexOf(tag) >= 0) {
    document.documentElement.dir = "rtl";
  }
  document.documentElement.lang = tag;
  var own = catalog[tag] || {};
  var english = catalog.en || {};
  // The text named `key` (browser_i18n.json) in the browser's language, else in English.
  window.glideSendText = function (key) {
    return has(own, key) ? own[key] : has(english, key) ? english[key] : key;
  };
})();
