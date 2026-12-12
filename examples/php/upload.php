<?php

declare(strict_types=1);

/**
 * Upload a file from your site to Open Drive and print a share link.
 *
 *   OPEN_DRIVE_URL=https://drive.example.com \
 *   OPEN_DRIVE_API_KEY=odk_... \
 *   php upload.php [path/to/file]
 *
 * With no file argument, the bundled sample.txt is uploaded.
 * The API key needs the `files:write` (or `uploads:create`) and
 * `shares:create` scopes. See README.md in this folder.
 */

use OpenDrive\OpenDriveClient;
use OpenDrive\OpenDriveException;

// No Composer needed for this example: a tiny autoloader pointing at
// the SDK in this repository. In a real project you would instead
// `require __DIR__ . '/vendor/autoload.php';` after installing the
// package (see sdks/php/README.md).
spl_autoload_register(static function (string $class): void {
    $prefix = 'OpenDrive\\';
    if (str_starts_with($class, $prefix)) {
        require __DIR__ . '/../../sdks/php/src/' . substr($class, strlen($prefix)) . '.php';
    }
});

$url = getenv('OPEN_DRIVE_URL') ?: '';
$apiKey = getenv('OPEN_DRIVE_API_KEY') ?: '';
if ($url === '' || $apiKey === '') {
    fwrite(STDERR, "Set OPEN_DRIVE_URL and OPEN_DRIVE_API_KEY first (see README.md).\n");
    exit(1);
}

$file = $argv[1] ?? __DIR__ . '/sample.txt';

try {
    // --- the whole integration, in a few lines -------------------------
    $drive = new OpenDriveClient($url, $apiKey);
    $uploaded = $drive->uploadFile($file);                       // resumable tus upload
    $share = $drive->createShareLink([                           // public link for it
        'file_id' => $uploaded['file_id'],
        'role' => 'viewer',
    ]);
    // -------------------------------------------------------------------

    echo "Uploaded {$uploaded['name']} ({$uploaded['size_bytes']} bytes)\n";
    echo "File ID:    {$uploaded['file_id']}\n";
    echo "Share link: {$share['url']}\n";
} catch (OpenDriveException $e) {
    fwrite(STDERR, "Open Drive error [{$e->errorCode}, HTTP {$e->status}]: {$e->getMessage()}\n");
    exit(1);
}
