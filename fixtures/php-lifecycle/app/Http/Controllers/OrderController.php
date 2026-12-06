<?php
namespace App\Http\Controllers;
use App\Services\OrderService;
use App\Events\OrderPlaced;
use Illuminate\Support\Facades\DB;
class OrderController {
    public function index(OrderService $service) { return $service->load(); }
    public function store() { return DB::transaction(function () { event(new OrderPlaced(1)); }); }
}
