<?php
// Usage: php scripts/upstream-oracle.php /path/to/pinned/laravel-brain artifacts/upstream-lifecycle.json
// Installs nothing, boots no target application, and does not access a database.
require $argv[1].'/vendor/autoload.php';
$container = new Illuminate\Container\Container;
Illuminate\Container\Container::setInstance($container);
$config = require $argv[1].'/config/laravel-brain.php';
$config['table_stats']['enabled'] = false;
$config['schema']['enabled'] = false;
$config['auto_discover_routes'] = false;
$container->instance('config', new Illuminate\Config\Repository(['app'=>['name'=>'Lifecycle'], 'laravel-brain'=>$config]));
$result = (new LaraMint\LaravelBrain\Analysis\ProjectAnalyzer)->analyze(dirname(__DIR__).'/fixtures/php-lifecycle', function () {});
file_put_contents($argv[2], $result->fullGraph->toJson());
echo 'Upstream reference: '.$result->fullGraph->nodeCount().' nodes, '.$result->fullGraph->edgeCount()." edges\n";
