(() => {
  const links = [...document.querySelectorAll('a.package')];
  const repo = 'emperorduck88/MortisBox';

  function displayHashes() {
    document.getElementById('checksums').replaceChildren(...links.map(link => {
      const line = document.createElement('p');
      line.textContent = link.pathname.split('/').pop();
      const hash = document.createElement('code');
      hash.textContent = link.dataset.hash;
      line.append(hash);
      return line;
    }));
  }

  // A release may be visible while the platform builds are still uploading.
  // Only replace the pinned set when all four assets can be verified together.
  async function refresh() {
    const response = await fetch('https://api.github.com/repos/' + repo + '/releases/latest', {
      credentials: 'omit', referrerPolicy: 'no-referrer', signal: AbortSignal.timeout(8000)
    });
    if (!response.ok) return;
    const {tag_name: tag, assets} = await response.json();
    if (!/^v\d+\.\d+\.\d+$/.test(tag) || !Array.isArray(assets)) return;
    const builds = links.map(link => {
      const name = 'MortisBox_' + tag.slice(1) + '_' + link.dataset.suffix;
      const url = 'https://github.com/' + repo + '/releases/download/' + tag + '/' + name;
      return assets.find(a => a.name === name && a.browser_download_url === url &&
        a.state === 'uploaded' && Number.isSafeInteger(a.size) && a.size > 0 &&
        /^sha256:[a-f0-9]{64}$/.test(a.digest));
    });
    if (!builds.every(Boolean)) return;
    links.forEach((link, i) => {
      const asset = builds[i];
      link.href = asset.browser_download_url;
      link.dataset.hash = asset.digest.slice(7);
      link.querySelector('small').textContent = (asset.size / 1e6).toFixed(2) + ' MB ↓';
    });
    document.getElementById('version').textContent = tag;
    displayHashes();
  }

  displayHashes();
  refresh().catch(() => { /* The versioned links still work offline from the API. */ });
})();
