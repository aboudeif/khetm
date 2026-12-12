<?php

declare(strict_types=1);

/**
 * Upload a file from your site to Khetm and print a share link.
 *
 *   KHETM_URL=https://khetm.example.com \
 *   KHETM_API_KEY=odk_... \
 *   php upload.php [path/to/file]
 *
 * With no file argument, the bundled sample.txt is uploaded.
 * The API key needs the `files:write` (or `uploads:create`) and
 * `shares:create` scopes. See README.md in this folder.
 */

use Khetm\KhetmClient;
use Khetm\KhetmException;

// No Composer needed for this example: a tiny autoloader pointing at
// the SDK in this repository. In a real project you would instead
// `require __DIR__ . '/vendor/autoload.php';` after installing the
// package (see sdks/php/README.md).
spl_autoload_register(static function (string $class): void {
    $prefix = 'Khetm\\';
    if (str_starts_with($class, $prefix)) {
        require __DIR__ . '/../../sdks/php/src/' . substr($class, strlen($prefix)) . '.php';
    }
});

// KHETM_* is the current name; OPEN_DRIVE_* is honoured as a
// legacy fallback for setups created before the rename.
$url = getenv('KHETM_URL') ?: getenv('OPEN_DRIVE_URL') ?: '';
$apiKey = getenv('KHETM_API_KEY') ?: getenv('OPEN_DRIVE_API_KEY') ?: '';
if ($url === '' || $apiKey === '') {
    fwrite(STDERR, "Set KHETM_URL and KHETM_API_KEY first (see README.md).\n");
    exit(1);
}

$file = $argv[1] ?? __DIR__ . '/sample.txt';

try {
    // --- the whole integration, in a few lines -------------------------
    $khetm = new KhetmClient($url, $apiKey);
    $uploaded = $khetm->uploadFile($file);                       // resumable tus upload
    $share = $khetm->createShareLink([                           // public link for it
        'file_id' => $uploaded['file_id'],
        'role' => 'viewer',
    ]);
    // -------------------------------------------------------------------

    echo "Uploaded {$uploaded['name']} ({$uploaded['size_bytes']} bytes)\n";
    echo "File ID:    {$uploaded['file_id']}\n";
    echo "Share link: {$share['url']}\n";
} catch (KhetmException $e) {
    fwrite(STDERR, "Khetm error [{$e->errorCode}, HTTP {$e->status}]: {$e->getMessage()}\n");
    exit(1);
}
